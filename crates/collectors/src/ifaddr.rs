//! Réseaux portés par les interfaces d'un pare-feu : la carte de topologie s'en
//! sert pour rattacher chaque équipement au pare-feu qui dessert son sous-réseau
//! et pour nommer les zones (CIDR, VLAN).
//!
//! On y trouve aussi la lecture des adresses d'invités que les hyperviseurs
//! rapportent (`<kind>_vm_ip_info`) : la carte et les moniteurs enfants
//! automatiques s'en servent pour reconnaître ou créer la machine.

use std::net::IpAddr;

use dumbmonit_proto::{MetricKind, Sample};

/// Au plus autant d'adresses publiées par invité : une VM a une ou deux
/// adresses utiles, au-delà ce sont des réseaux internes (ponts Docker…).
pub const MAX_GUEST_IPS: usize = 4;

/// Une adresse d'invité qui peut désigner la machine : ni boucle locale, ni
/// lien local, ni adresse non spécifiée ou multicast. Accepte un préfixe
/// (`/24`) ou une zone (`%eth0`), qui sont retirés.
pub fn guest_ip(text: &str) -> Option<IpAddr> {
    let text = text.trim().split('/').next()?.split('%').next()?;
    let ip: IpAddr = text.parse().ok()?;
    let link_local = match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unicast_link_local(),
    };
    (!ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() && !link_local).then_some(ip)
}

/// Les adresses utiles d'un invité, sans doublon, dans l'ordre rapporté et
/// bornées à [`MAX_GUEST_IPS`] (IPv4 d'abord : c'est elle qu'on sonde).
pub fn guest_ips<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    for ip in texts.into_iter().filter_map(guest_ip) {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out.sort_by_key(|ip| ip.is_ipv6());
    out.truncate(MAX_GUEST_IPS);
    out
}

/// Étiquette de VLAN d'un nom d'interface, quand le nom la porte :
/// `igb0.10`, `vlan0.20`, `ix1.100` (suffixe après le point) ou `vlan30`,
/// `vlan_40` (nombre collé à « vlan », sans zéro initial : `vlan01` est un
/// numéro d'instance, pas une étiquette).
pub fn vlan_hint(name: &str) -> Option<u16> {
    let lower = name.trim().to_lowercase();
    let valid = |digits: &str| -> Option<u16> {
        let tag: u16 = digits.parse().ok()?;
        (1..=4094).contains(&tag).then_some(tag)
    };
    if let Some((_, tail)) = lower.rsplit_once('.')
        && !tail.is_empty()
        && tail.bytes().all(|b| b.is_ascii_digit())
    {
        return valid(tail);
    }
    let (_, tail) = lower.rsplit_once("vlan")?;
    let digits: String =
        tail.trim_start_matches(['_', '-', ' ']).chars().take_while(char::is_ascii_digit).collect();
    if digits.len() < 2 || digits.starts_with('0') {
        return None;
    }
    valid(&digits)
}

/// Une série `<kind>_interface_address_info` : l'adresse (avec son préfixe)
/// d'une interface, son nom lisible et son VLAN quand on le connaît.
pub fn address_sample(
    metric: &str,
    interface: &str,
    description: &str,
    address: &str,
    vlan: Option<u16>,
    ts_ms: i64,
) -> Sample {
    let mut sample = Sample::new(metric, 1.0, MetricKind::Gauge, ts_ms)
        .with_label("interface", interface)
        .with_label("description", description)
        .with_label("address", address);
    if let Some(tag) = vlan {
        sample = sample.with_label("vlan", tag.to_string());
    }
    sample
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_adresses_dinvite_utiles_sont_gardees_bornees_et_ipv4_dabord() {
        assert_eq!(guest_ip("192.168.1.5/24"), Some("192.168.1.5".parse().unwrap()));
        assert_eq!(guest_ip("fe80::1%eth0"), None);
        assert_eq!(guest_ip("169.254.0.3"), None);
        assert_eq!(guest_ip("127.0.0.1"), None);
        assert_eq!(guest_ip("0.0.0.0"), None);
        assert_eq!(guest_ip("n/a"), None);
        let ips = guest_ips([
            "2001:db8::5",
            "10.0.0.5",
            "10.0.0.5",
            "10.0.1.5",
            "10.0.2.5",
            "10.0.3.5",
            "fe80::1",
        ]);
        let shown: Vec<String> = ips.iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["10.0.0.5", "10.0.1.5", "10.0.2.5", "10.0.3.5"]);
    }

    #[test]
    fn le_vlan_se_lit_dans_le_nom_de_linterface() {
        assert_eq!(vlan_hint("igb0.10"), Some(10));
        assert_eq!(vlan_hint("vlan0.20"), Some(20));
        assert_eq!(vlan_hint("vlan30"), Some(30));
        assert_eq!(vlan_hint("VLAN_40"), Some(40));
        assert_eq!(vlan_hint("vlan01"), None, "numéro d'instance");
        assert_eq!(vlan_hint("igb1"), None);
        assert_eq!(vlan_hint("ix0.5000"), None);
        assert_eq!(vlan_hint("lan"), None);
    }
}
