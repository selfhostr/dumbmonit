//! Import de définitions LibreNMS (OS et découverte).
//!
//! Les fichiers ci-dessous sont écrits pour ces tests (équipement fictif,
//! numéro d'entreprise 99999) : aucune définition LibreNMS n'est reprise.

use dumbmonit_pack::Pack;
use dumbmonit_pack::import::{
    Conversion, ImportOptions, Outcome, SourceFormat, convert, convert_many,
};

const OS: &str = r#"
os: acmeos
text: 'Acme Power Unit'
type: power
group: acme
icon: acme
mib_dir: acme
over:
  - { graph: device_current, text: Current }
discovery:
  - sysObjectId:
      - .1.3.6.1.4.1.99999.1.
  - sysDescr:
      - Acme PU
"#;

const DISCOVERY: &str = r#"
mib: ACME-MIB
modules:
  os:
    hardware: ACME-MIB::acmeModel.0
  sensors:
    pre-cache:
      data: ACME-MIB::acmeTable
    temperature:
      data:
        - oid: acmeTempTable
          value: acmeTempValue
          num_oid: '.1.3.6.1.4.1.99999.2.1.3.{{ $index }}'
          descr: 'Probe {{ $acmeTempName }}'
          index: '{{ $index }}'
          divisor: 10
          low_limit: 5
          warn_limit: 45
          high_limit: 60
        - oid: acmeAmbient.0
          num_oid: '.1.3.6.1.4.1.99999.3.1.0'
          descr: Ambient
          user_func: celsius_to_fahrenheit
    voltage:
      data:
        - oid: acmeMains
          num_oid: .1.3.6.1.4.1.99999.3.2.0
          descr: Mains
          multiplier: 0.1
          high_limit: '{{ $limit }}'
    fanspeed:
      data:
        - oid: acmeFan
          descr: Fan
    state:
      data:
        - oid: acmePsuTable
          value: acmePsuState
          num_oid: '.1.3.6.1.4.1.99999.4.1.2.{{ $index }}'
          descr: Power supply
          index: '{{ $index }}'
          states:
            - { value: 1, generic: 0, graph: 0, descr: ok }
            - { value: 2, generic: 1, graph: 0, descr: degraded }
            - { value: 3, generic: 2, graph: 0, descr: failed }
            - { value: 4, generic: 3, graph: 0, descr: unknown }
  mempools:
    data:
      - percent_used: .1.3.6.1.4.1.99999.5.1.0
        descr: Memory
        warn_percent: 85
      - total: .1.3.6.1.4.1.99999.5.2.0
        used: .1.3.6.1.4.1.99999.5.3.0
        descr: Buffer
        precision: 1024
  processors:
    data:
      - oid: acmeCpu
        num_oid: '.1.3.6.1.4.1.99999.6.1.{{ $index }}'
        descr: 'CPU {{ $index }}'
  ports:
    data: []
"#;

fn run(texts: &[&str]) -> Conversion {
    convert_many(texts, &ImportOptions::default()).expect("fichiers reconnus")
}

fn entry<'a>(conversion: &'a Conversion, name: &str) -> &'a dumbmonit_pack::import::ReportEntry {
    conversion
        .report
        .iter()
        .find(|entry| entry.name.contains(name))
        .unwrap_or_else(|| panic!("{name} absent du rapport : {:#?}", conversion.report))
}

#[test]
fn un_os_et_sa_decouverte_donnent_un_paquet() {
    let conversion = run(&[OS, DISCOVERY]);
    assert_eq!(conversion.format, SourceFormat::Librenms);
    assert!(conversion.is_installable(), "{:?}\n{}", conversion.errors, conversion.yaml);
    let pack = Pack::parse(&conversion.yaml).expect("paquet valide");
    assert_eq!(pack.snmp_profiles().len(), 1);
    assert_eq!(conversion.pack_id, "acme-power-unit");
    // 2 températures, 1 tension, 1 état, 1 pourcentage, 2 octets, 1 processeur.
    assert_eq!(conversion.summary.snmp_metrics, 8);
    let yaml = &conversion.yaml;
    assert!(yaml.contains("sysobjectid"), "{yaml}");
    assert!(yaml.contains("\"1.3.6.1.4.1.99999.1\""), "{yaml}");
    // La colonne parcourue perd son `{{ $index }}` ; le diviseur devient une échelle.
    assert!(yaml.contains("\"1.3.6.1.4.1.99999.2.1.3\""), "{yaml}");
    assert!(yaml.contains("scale: 0.1"), "{yaml}");
    assert!(yaml.contains("\"1.3.6.1.4.1.99999.3.1.0\""), "{yaml}");
}

#[test]
fn les_limites_et_les_etats_deviennent_des_regles() {
    let conversion = run(&[OS, DISCOVERY]);
    let yaml = &conversion.yaml;
    // Limites de température : trois règles, seuils lus tels quels.
    for (threshold, op, severity) in
        [("60.0", ">", "critical"), ("45.0", ">", "warning"), ("5.0", "<", "critical")]
    {
        assert!(
            yaml.contains(&format!("threshold: {threshold}")),
            "seuil {threshold} absent : {yaml}"
        );
        assert!(yaml.contains(&format!("op: \"{op}\"")), "{yaml}");
        assert!(yaml.contains(&format!("severity: \"{severity}\"")), "{yaml}");
    }
    // États : generic 1 avertit, 2 est critique, 3 n'alerte pas.
    assert!(yaml.contains("== bool 2"), "{yaml}");
    assert!(yaml.contains("== bool 3"), "{yaml}");
    assert!(!yaml.contains("== bool 4"), "{yaml}");
    assert!(yaml.contains("Power supply (1 = ok, 2 = degraded, 3 = failed, 4 = unknown)"));
    // Mémoire : warn_percent 85.
    assert!(yaml.contains("threshold: 85.0"), "{yaml}");
    // 3 limites + 2 états + 1 mémoire.
    assert_eq!(conversion.summary.rules.len(), 6, "{:?}", conversion.summary.rules);
}

#[test]
fn le_rapport_distingue_repris_approche_et_ignore() {
    let conversion = run(&[OS, DISCOVERY]);
    // Gabarit dans le libellé et colonne parcourue : approché.
    assert_eq!(entry(&conversion, "temperature: Probe").outcome, Outcome::Partial);
    assert!(entry(&conversion, "temperature: Probe").reason.contains("label template"));
    // `user_func` PHP : approché, valeur brute conservée.
    let ambient = entry(&conversion, "temperature: Ambient");
    assert_eq!(ambient.outcome, Outcome::Partial);
    assert!(ambient.reason.contains("user_func"));
    // Limite en gabarit : approché, sans règle.
    let mains = entry(&conversion, "voltage: Mains");
    assert_eq!(mains.outcome, Outcome::Partial);
    assert!(mains.reason.contains("high_limit is not a number"));
    // Sans num_oid ni OID numérique : ignoré.
    let fan = entry(&conversion, "fanspeed: Fan");
    assert_eq!(fan.outcome, Outcome::Ignored);
    assert!(fan.reason.contains("numeric OID"));
    // Mémoire en pourcentage : reprise ; octets sans pourcentage : approché.
    assert_eq!(entry(&conversion, "mempool: Memory").outcome, Outcome::Converted);
    assert_eq!(entry(&conversion, "mempool: Buffer").outcome, Outcome::Partial);
    // Modules et pré-cache non repris, règles sysDescr ignorées.
    assert!(
        conversion
            .report
            .iter()
            .any(|e| e.element == "module" && e.name == "os" && e.outcome == Outcome::Ignored)
    );
    assert_eq!(entry(&conversion, "pre-cache").outcome, Outcome::Ignored);
    assert!(
        entry(&conversion, "acmeos").reason.contains("sysDescr") || {
            conversion.report.iter().any(|e| e.reason.contains("sysDescr"))
        }
    );
    assert!(
        conversion.report.iter().any(|e| e.element == "os settings" && e.reason.contains("over")),
        "{:#?}",
        conversion.report
    );
    let summary = &conversion.summary;
    assert_eq!(summary.converted + summary.partial + summary.ignored, conversion.report.len());
    assert!(summary.ignored >= 3 && summary.partial >= 5 && summary.converted >= 2, "{summary:?}");
}

#[test]
fn un_fichier_de_decouverte_seul_suffit_et_un_prefixe_donne_est_garde() {
    let options =
        ImportOptions { sysobjectid: vec!["1.3.6.1.4.1.12345".into()], ..Default::default() };
    let conversion = convert(DISCOVERY, &options).expect("reconnu");
    assert_eq!(conversion.format, SourceFormat::Librenms);
    assert!(conversion.is_installable(), "{:?}", conversion.errors);
    assert_eq!(conversion.pack_id, "acme-mib");
    assert!(conversion.yaml.contains("1.3.6.1.4.1.12345"));
}

#[test]
fn un_os_sans_decouverte_ne_produit_rien() {
    let conversion = convert(OS, &ImportOptions::default()).expect("reconnu");
    assert!(!conversion.is_installable());
    assert!(conversion.report.iter().any(|e| e.reason.contains("discovery file")));
}

#[test]
fn un_yaml_invalide_donne_une_erreur_claire() {
    let error = convert("modules:\n  sensors: [unclosed", &ImportOptions::default())
        .expect_err("YAML invalide");
    assert!(error.0.contains("neither YAML nor XML"), "{}", error.0);
    let error = convert_many(&[OS, "zabbix_export: {}"], &ImportOptions::default())
        .expect_err("mélange refusé");
    assert!(error.0.contains("LibreNMS"), "{}", error.0);
    let error = convert("os: acme\ntext: Acme\n", &ImportOptions::default());
    assert!(error.is_ok());
    let error = convert("just: text\n", &ImportOptions::default()).expect_err("inconnu");
    assert!(error.0.contains("LibreNMS"), "{}", error.0);
}
