//! Cartes graphiques : usage, mémoire vidéo, température, puissance, fréquence.
//!
//! Trois familles, trois sources, une seule mise en forme :
//!
//! * **Nvidia** : `nvidia-smi --query-gpu=… --format=csv,noheader,nounits`, le
//!   seul moyen stable de lire ces valeurs sans lier la NVML ;
//! * **AMD** : le pilote `amdgpu` expose tout dans `/sys/class/drm/cardN/device`
//!   (`gpu_busy_percent`, `mem_info_vram_used`, `mem_info_vram_total`) et son
//!   `hwmon` (`temp1_input`, `power1_average`, `freq1_input`) ;
//! * **Intel** : `i915` donne la fréquence réelle (`gt_act_freq_mhz`), `xe`
//!   la sienne sous `device/tile0/gt0/freq0/act_freq` ; l'usage n'est publié
//!   que si le pilote l'expose (`gpu_busy_percent`), ce qui est rare — le reste
//!   passe par les compteurs de performance, qu'on ne lit pas.
//!
//! Règle du module, comme pour les sondes : **ce qui manque ne produit aucune
//! série, et jamais d'erreur**. Pas de `nvidia-smi`, pas de pilote, pas de
//! fichier : la machine n'a simplement pas de carte à décrire.
//!
//! Linux seulement pour la lecture de `sysfs` ; `nvidia-smi` existe aussi sous
//! Windows et y est lu de la même façon.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::Path;
use std::time::Duration;

use dumbmonit_proto::{MetricKind, Sample};
use tracing::debug;

/// Plafond de cartes décrites : au-delà, une machine de calcul à seize cartes
/// reste lisible sans exploser le nombre de séries.
pub const MAX_GPUS: usize = 16;

/// Délai accordé à `nvidia-smi`. Il répond en une fraction de seconde ; un
/// pilote bloqué, lui, ne répond jamais.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// `nvidia-smi` absent : on ne le recherche qu'à cet intervalle, pour qu'une
/// installation ultérieure du pilote finisse par se voir sans relancer un
/// processus voué à l'échec à chaque cycle.
const ABSENT_RECHECK: Duration = Duration::from_secs(600);

/// Champs demandés à `nvidia-smi`, dans cet ordre.
const NVIDIA_QUERY: &str = "index,name,utilization.gpu,memory.used,memory.total,\
                            temperature.gpu,power.draw,clocks.sm";

const VENDOR_AMD: &str = "0x1002";
const VENDOR_INTEL: &str = "0x8086";
const VENDOR_NVIDIA: &str = "0x10de";

/// Une carte graphique à un instant donné. Chaque champ absent signifie « non
/// lisible sur cette carte » et ne produit pas de série.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuStat {
    /// Identifiant stable sur la machine : `nvidia0`, `amd1`, `intel0` (rang
    /// `nvidia-smi` pour Nvidia, numéro de la carte DRM pour les autres).
    pub gpu: String,
    /// Modèle, tel que le pilote le nomme.
    pub name: String,
    pub vendor: &'static str,
    pub utilization_percent: Option<f64>,
    pub memory_used_bytes: Option<f64>,
    pub memory_total_bytes: Option<f64>,
    pub temperature_celsius: Option<f64>,
    pub power_watts: Option<f64>,
    pub frequency_mhz: Option<f64>,
}

/// Toutes les cartes lisibles de la machine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuReport {
    pub gpus: Vec<GpuStat>,
}

/// Traduit les cartes en échantillons : une série par grandeur et par carte,
/// étiquetées `gpu` (l'identifiant) et `name` (le modèle).
pub fn samples(report: &GpuReport, now_ms: i64) -> Vec<Sample> {
    let mut samples = Vec::new();
    for gpu in report.gpus.iter().take(MAX_GPUS) {
        let mut push = |metric: &str, value: Option<f64>| {
            if let Some(value) = value.filter(|v| v.is_finite()) {
                samples.push(
                    Sample::new(metric, value, MetricKind::Gauge, now_ms)
                        .with_label("gpu", &gpu.gpu)
                        .with_label("name", &gpu.name)
                        .with_label("vendor", gpu.vendor),
                );
            }
        };
        push("gpu_utilization_percent", gpu.utilization_percent.map(|v| v.clamp(0.0, 100.0)));
        push("gpu_memory_used_bytes", gpu.memory_used_bytes);
        push("gpu_memory_total_bytes", gpu.memory_total_bytes);
        // Le pourcentage est dérivé ici plutôt qu'à la lecture : c'est lui que
        // la règle livrée « mémoire vidéo pleine » compare, sans division.
        let used_percent = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) if total > 0.0 => Some((used / total * 100.0).min(100.0)),
            _ => None,
        };
        push("gpu_memory_used_percent", used_percent);
        push("gpu_temperature_celsius", gpu.temperature_celsius.filter(|c| plausible_celsius(*c)));
        push("gpu_power_watts", gpu.power_watts.filter(|w| *w >= 0.0));
        push("gpu_frequency_mhz", gpu.frequency_mhz.filter(|f| *f > 0.0));
    }
    samples
}

/// Même borne que les sondes : une carte qui rend 0 °C ou 255 °C ne mesure rien.
fn plausible_celsius(celsius: f64) -> bool {
    celsius.is_finite() && (1.0..=150.0).contains(&celsius)
}

// ----------------------------------------------------------------- Nvidia

/// Une valeur de `nvidia-smi`, `None` pour `[N/A]`, `[Not Supported]` et
/// consorts.
fn nvidia_number(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Analyse la sortie CSV de `nvidia-smi` (sans en-tête ni unités).
///
/// Le nom du modèle est la seule colonne libre : s'il contenait une virgule,
/// les colonnes numériques sont relues depuis la fin.
pub fn parse_nvidia(csv: &str) -> Vec<GpuStat> {
    let mut gpus = Vec::new();
    for line in csv.lines() {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.len() < 8 {
            continue;
        }
        let Ok(index) = fields[0].parse::<u32>() else { continue };
        let numbers = &fields[fields.len() - 6..];
        let name = fields[1..fields.len() - 6].join(",");
        let mib = |raw: &str| nvidia_number(raw).map(|v| v * 1024.0 * 1024.0);
        gpus.push(GpuStat {
            gpu: format!("nvidia{index}"),
            name: if name.is_empty() { "NVIDIA GPU".to_string() } else { name },
            vendor: "nvidia",
            utilization_percent: nvidia_number(numbers[0]),
            memory_used_bytes: mib(numbers[1]),
            memory_total_bytes: mib(numbers[2]),
            temperature_celsius: nvidia_number(numbers[3]),
            power_watts: nvidia_number(numbers[4]),
            frequency_mhz: nvidia_number(numbers[5]),
        });
    }
    gpus
}

/// Ce que donne une tentative de lecture par `nvidia-smi`.
enum NvidiaOutcome {
    Read(Vec<GpuStat>),
    /// Le programme n'existe pas sur cette machine.
    Absent,
    /// Il existe mais n'a rien rendu d'exploitable (pilote déchargé, délai).
    Nothing,
}

async fn read_nvidia(bin: &str) -> NvidiaOutcome {
    let query = format!("--query-gpu={NVIDIA_QUERY}");
    let output = tokio::time::timeout(
        COMMAND_TIMEOUT,
        tokio::process::Command::new(bin)
            .args([query.as_str(), "--format=csv,noheader,nounits"])
            .kill_on_drop(true)
            .output(),
    )
    .await;
    match output {
        Ok(Ok(output)) if output.status.success() => {
            NvidiaOutcome::Read(parse_nvidia(&String::from_utf8_lossy(&output.stdout)))
        }
        Ok(Ok(_)) => NvidiaOutcome::Nothing,
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => NvidiaOutcome::Absent,
        Ok(Err(error)) => {
            debug!(%error, "nvidia-smi could not be run");
            NvidiaOutcome::Nothing
        }
        Err(_) => {
            debug!("nvidia-smi timed out");
            NvidiaOutcome::Nothing
        }
    }
}

// ----------------------------------------------------------------- sysfs

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|text| text.trim().to_string())
}

fn read_number(path: &Path) -> Option<f64> {
    read_trimmed(path)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Premier répertoire `hwmon*` d'une carte, s'il y en a un.
fn hwmon_dir(device: &Path) -> Option<std::path::PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(device.join("hwmon"))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("hwmon"))
        })
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

/// Lit une carte DRM (`/sys/class/drm/cardN`). `None` : ni AMD ni Intel, ou
/// carte Nvidia (laissée à `nvidia-smi`).
pub fn read_drm_card(card: &Path) -> Option<GpuStat> {
    let number = card.file_name()?.to_str()?.strip_prefix("card")?.parse::<u32>().ok()?;
    let device = card.join("device");
    let vendor_id = read_trimmed(&device.join("vendor"))?.to_ascii_lowercase();
    let device_id = read_trimmed(&device.join("device")).unwrap_or_default();
    let hwmon = hwmon_dir(&device);
    let hw = |file: &str| hwmon.as_ref().and_then(|dir| read_number(&dir.join(file)));
    let product = read_trimmed(&device.join("product_name")).filter(|name| !name.is_empty());
    let fallback = |brand: &str| format!("{brand} GPU {device_id}").trim().to_string();
    match vendor_id.as_str() {
        VENDOR_AMD => Some(GpuStat {
            gpu: format!("amd{number}"),
            name: product.unwrap_or_else(|| fallback("AMD")),
            vendor: "amd",
            utilization_percent: read_number(&device.join("gpu_busy_percent")),
            memory_used_bytes: read_number(&device.join("mem_info_vram_used")),
            memory_total_bytes: read_number(&device.join("mem_info_vram_total"))
                .filter(|total| *total > 0.0),
            // Millidegrés, microwatts, hertz.
            temperature_celsius: hw("temp1_input").map(|v| v / 1000.0),
            power_watts: hw("power1_average").or_else(|| hw("power1_input")).map(|v| v / 1e6),
            frequency_mhz: hw("freq1_input").map(|v| v / 1e6),
        }),
        VENDOR_INTEL => {
            let frequency = read_number(&card.join("gt_act_freq_mhz"))
                .or_else(|| read_number(&device.join("tile0/gt0/freq0/act_freq")))
                .or_else(|| read_number(&card.join("gt_cur_freq_mhz")));
            let stat = GpuStat {
                gpu: format!("intel{number}"),
                name: product.unwrap_or_else(|| fallback("Intel")),
                vendor: "intel",
                utilization_percent: read_number(&device.join("gpu_busy_percent")),
                memory_used_bytes: None,
                memory_total_bytes: None,
                temperature_celsius: hw("temp1_input").map(|v| v / 1000.0),
                power_watts: None,
                frequency_mhz: frequency,
            };
            // Une carte Intel dont on ne lit rien n'apprend rien à personne.
            let readable = stat.utilization_percent.is_some()
                || stat.temperature_celsius.is_some()
                || stat.frequency_mhz.is_some();
            readable.then_some(stat)
        }
        VENDOR_NVIDIA => None,
        _ => None,
    }
}

/// Toutes les cartes AMD et Intel sous `root` (`/sys/class/drm`).
pub fn read_drm(root: &Path) -> Vec<GpuStat> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut cards: Vec<(u32, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            // `card0` seulement : `card0-DP-1` est un connecteur, `renderD128`
            // un nœud de rendu de la même carte.
            let number = name.strip_prefix("card")?.parse::<u32>().ok()?;
            Some((number, entry.path()))
        })
        .collect();
    cards.sort_by_key(|(number, _)| *number);
    cards.into_iter().filter_map(|(_, path)| read_drm_card(&path)).collect()
}

// ----------------------------------------------------------------- lecture

/// Lecteur des cartes graphiques, conservé d'un cycle à l'autre.
pub struct GpuProbe {
    enabled: bool,
    nvidia_bin: String,
    /// `nvidia-smi` introuvable : instant de la prochaine recherche.
    nvidia_absent_until: Option<tokio::time::Instant>,
}

impl GpuProbe {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, nvidia_bin: "nvidia-smi".to_string(), nvidia_absent_until: None }
    }

    /// Un cycle. `None` : aucune carte lisible — aucune série n'est émise.
    pub async fn read(&mut self) -> Option<GpuReport> {
        if !self.enabled {
            return None;
        }
        let mut gpus = Vec::new();
        let now = tokio::time::Instant::now();
        if self.nvidia_absent_until.is_none_or(|until| now >= until) {
            match read_nvidia(&self.nvidia_bin).await {
                NvidiaOutcome::Read(found) => {
                    self.nvidia_absent_until = None;
                    gpus.extend(found);
                }
                NvidiaOutcome::Absent => {
                    if self.nvidia_absent_until.is_none() {
                        debug!("nvidia-smi not found, Nvidia cards not reported");
                    }
                    self.nvidia_absent_until = Some(now + ABSENT_RECHECK);
                }
                NvidiaOutcome::Nothing => {}
            }
        }
        #[cfg(target_os = "linux")]
        gpus.extend(read_drm(Path::new("/sys/class/drm")));
        if gpus.is_empty() { None } else { Some(GpuReport { gpus }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_smi_output_becomes_one_card_per_line() {
        let csv = "0, NVIDIA GeForce RTX 3080, 37, 2048, 10240, 61, 118.52, 1710\n\
                   1, Tesla T4, [N/A], 0, 15360, 40, [Not Supported], 300\n\
                   garbage line\n";
        let gpus = parse_nvidia(csv);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].gpu, "nvidia0");
        assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 3080");
        assert_eq!(gpus[0].utilization_percent, Some(37.0));
        assert_eq!(gpus[0].memory_used_bytes, Some(2048.0 * 1024.0 * 1024.0));
        assert_eq!(gpus[0].power_watts, Some(118.52));
        assert_eq!(gpus[0].frequency_mhz, Some(1710.0));
        assert_eq!(gpus[1].utilization_percent, None, "[N/A] is not a value");
        assert_eq!(gpus[1].power_watts, None);
    }

    #[test]
    fn a_model_name_with_a_comma_keeps_the_numbers_in_place() {
        let gpus = parse_nvidia("2, Quadro, Special, 5, 1, 2, 50, 30, 900\n");
        assert_eq!(gpus[0].name, "Quadro,Special");
        assert_eq!(gpus[0].utilization_percent, Some(5.0));
        assert_eq!(gpus[0].frequency_mhz, Some(900.0));
    }

    #[test]
    fn each_readable_value_becomes_a_labelled_series_and_the_rest_nothing() {
        let report = GpuReport {
            gpus: vec![GpuStat {
                gpu: "amd0".into(),
                name: "Radeon RX 6800".into(),
                vendor: "amd",
                utilization_percent: Some(12.0),
                memory_used_bytes: Some(4.0e9),
                memory_total_bytes: Some(16.0e9),
                temperature_celsius: Some(0.0),
                power_watts: None,
                frequency_mhz: Some(2100.0),
            }],
        };
        let samples = samples(&report, 5);
        let names: Vec<&str> = samples.iter().map(|s| s.metric.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "gpu_utilization_percent",
                "gpu_memory_used_bytes",
                "gpu_memory_total_bytes",
                "gpu_memory_used_percent",
                "gpu_frequency_mhz",
            ],
            "0 °C is implausible and no power was read"
        );
        assert_eq!(samples[3].value, 25.0);
        assert_eq!(samples[0].labels.get("gpu").map(String::as_str), Some("amd0"));
        assert_eq!(samples[0].labels.get("name").map(String::as_str), Some("Radeon RX 6800"));
        assert!(samples.iter().all(|s| s.kind == MetricKind::Gauge));
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn amd_and_intel_cards_are_read_from_sysfs_and_connectors_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let amd = root.join("card1/device");
        write(&amd.join("vendor"), "0x1002\n");
        write(&amd.join("device"), "0x73bf\n");
        write(&amd.join("gpu_busy_percent"), "42\n");
        write(&amd.join("mem_info_vram_used"), "1073741824\n");
        write(&amd.join("mem_info_vram_total"), "17179869184\n");
        write(&amd.join("hwmon/hwmon3/temp1_input"), "55000\n");
        write(&amd.join("hwmon/hwmon3/power1_average"), "35000000\n");
        write(&amd.join("hwmon/hwmon3/freq1_input"), "2400000000\n");
        let intel = root.join("card0");
        write(&intel.join("device/vendor"), "0x8086\n");
        write(&intel.join("gt_act_freq_mhz"), "350\n");
        let nvidia = root.join("card2/device");
        write(&nvidia.join("vendor"), "0x10de\n");
        write(&root.join("card1-DP-1/status"), "connected\n");
        std::fs::create_dir_all(root.join("renderD128")).unwrap();

        let gpus = read_drm(root);
        assert_eq!(gpus.len(), 2, "{gpus:?}");
        assert_eq!(gpus[0].gpu, "intel0");
        assert_eq!(gpus[0].frequency_mhz, Some(350.0));
        assert_eq!(gpus[0].utilization_percent, None);
        let amd = &gpus[1];
        assert_eq!(amd.gpu, "amd1");
        assert_eq!(amd.name, "AMD GPU 0x73bf");
        assert_eq!(amd.utilization_percent, Some(42.0));
        assert_eq!(amd.temperature_celsius, Some(55.0));
        assert_eq!(amd.power_watts, Some(35.0));
        assert_eq!(amd.frequency_mhz, Some(2400.0));
        assert_eq!(amd.memory_total_bytes, Some(17_179_869_184.0));
    }

    #[test]
    fn an_intel_card_that_exposes_nothing_is_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("card0/device/vendor"), "0x8086\n");
        assert!(read_drm(dir.path()).is_empty());
        assert!(read_drm(&dir.path().join("missing")).is_empty());
    }

    #[tokio::test]
    async fn a_machine_without_tools_or_cards_reports_nothing() {
        let mut probe = GpuProbe::new(false);
        assert!(probe.read().await.is_none(), "disabled: no series");
        let mut probe = GpuProbe::new(true);
        probe.nvidia_bin = "dumbmonit-no-such-nvidia-smi".into();
        // Sans `nvidia-smi` : aucune erreur, la recherche est seulement espacée.
        let _ = probe.read().await;
        assert!(probe.nvidia_absent_until.is_some());
    }
}
