//! Le plan, sans base : règles, rapprochement (aucun doublon), migrations,
//! disparitions.

use super::*;

const SCOPE: &str = "proxmox/cluster=lab";

fn target(id: TargetId, name: &str, address: &str, kind: &str) -> Existing {
    Existing {
        id,
        name: name.into(),
        address: address.into(),
        kind: kind.into(),
        client: 1,
        enabled: true,
        ..Default::default()
    }
}

fn guest(vmid: &str, name: &str, node: &str, ips: &[&str]) -> Item {
    Item {
        key: format!("{SCOPE}/guest/{vmid}"),
        kind: ItemKind::Vm,
        name: name.into(),
        node: Some(node.into()),
        node_key: Some(format!("{SCOPE}/node/{node}")),
        ips: ips.iter().map(|ip| ip.parse().unwrap()).collect(),
        macs: Vec::new(),
        tags: Vec::new(),
        running: true,
    }
}

fn node(name: &str) -> Item {
    Item {
        key: format!("{SCOPE}/node/{name}"),
        kind: ItemKind::Node,
        name: name.into(),
        node: None,
        node_key: None,
        ips: Vec::new(),
        macs: Vec::new(),
        tags: Vec::new(),
        running: true,
    }
}

fn link(id: i64, key: &str, target: Option<TargetId>, adopted: bool) -> Link {
    Link {
        id,
        origin_key: key.into(),
        source_id: Some(1),
        target_id: target,
        item_kind: "vm".into(),
        external_name: String::new(),
        address: String::new(),
        adopted,
        parent_set: None,
        paused: false,
        missing_since: None,
    }
}

fn node_link(id: i64, name: &str, target: TargetId) -> Link {
    let key = format!("{SCOPE}/node/{name}");
    Link { item_kind: "node".into(), ..link(id, &key, Some(target), false) }
}

struct Fixture {
    root: Existing,
    rules: Rules,
    targets: Vec<Existing>,
    links: Vec<Link>,
    neighbours: HashMap<String, Vec<IpAddr>>,
    active: HashSet<TargetId>,
    observed: bool,
    now: DateTime<Utc>,
}

impl Fixture {
    /// Un cluster Proxmox (moniteur 1) joint à `https://pve1.lab.lan:8006`.
    fn new() -> Self {
        let root = target(1, "pve-cluster", "https://pve1.lab.lan:8006", "proxmox");
        Self {
            targets: vec![root.clone()],
            root,
            rules: Rules::default(),
            links: Vec::new(),
            neighbours: HashMap::new(),
            active: HashSet::from([1]),
            observed: true,
            now: Utc::now(),
        }
    }

    fn with(mut self, target: Existing) -> Self {
        self.targets.push(target);
        self
    }

    fn plan(&self, items: &[Item]) -> Vec<Step> {
        let ctx = Context {
            root: &self.root,
            rules: &self.rules,
            targets: &self.targets,
            links: &self.links,
            neighbours: &self.neighbours,
            active_roots: &self.active,
            observed: self.observed,
            now: self.now,
        };
        plan(items, &ctx)
    }
}

fn step<'a>(steps: &'a [Step], name: &str) -> &'a Step {
    steps.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name} absent : {steps:#?}"))
}

#[test]
fn les_motifs_et_les_etiquettes_trient_les_enfants() {
    assert!(glob("web*", "web01"));
    assert!(glob("*-db-?", "prod-db-1"));
    assert!(!glob("web*", "db01"));
    assert!(glob("*", ""));

    let mut rules = Rules { include: vec!["web*".into()], ..Rules::default() };
    let mut web = guest("100", "Web01", "pve1", &[]);
    assert!(accepts(&rules, &web), "sans casse");
    rules.exclude = vec!["*01".into()];
    assert!(!accepts(&rules, &web), "l'exclusion l'emporte");

    let rules = Rules { tags: vec!["Prod".into()], ..Rules::default() };
    assert!(!accepts(&rules, &web));
    web.tags = vec!["prod".into()];
    assert!(accepts(&rules, &web));
    assert!(accepts(&rules, &node("pve1")), "un nœud n'a pas d'étiquette");

    let rules = Rules { containers: false, ..Rules::default() };
    web.kind = ItemKind::Container;
    assert!(!accepts(&rules, &web));
}

#[test]
fn un_cluster_cree_ses_noeuds_puis_range_ses_invites_dessous() {
    let fixture = Fixture::new();
    let steps = fixture.plan(&[guest("100", "web", "pve2", &["10.0.0.50"]), node("pve2")]);
    assert_eq!(steps[0].name, "pve2", "les nœuds d'abord");
    let pve2 = step(&steps, "pve2");
    assert_eq!(pve2.action, Action::Create);
    assert_eq!(pve2.address.as_deref(), Some("pve2.lab.lan"), "domaine du parent");
    assert_eq!(pve2.parent_id, Some(1));
    let web = step(&steps, "web");
    assert_eq!(web.action, Action::Create);
    assert_eq!(web.address.as_deref(), Some("10.0.0.50"));
    assert_eq!(web.parent_key.as_deref(), Some("proxmox/cluster=lab/node/pve2"));
    assert_eq!(web.parent_name.as_deref(), Some("pve2"));
}

#[test]
fn un_ping_ou_un_http_sur_la_meme_adresse_est_lie_et_jamais_double() {
    let fixture = Fixture::new().with(target(5, "web ping", "10.0.0.50", "ping")).with(target(
        6,
        "web site",
        "http://10.0.0.50:8080/health",
        "http",
    ));
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    let web = step(&steps, "web");
    assert_eq!(web.action, Action::Link);
    assert_eq!(web.target_id, Some(5), "le ping représente la machine mieux que le site");
    assert_eq!(web.matched_by, Some(MatchedBy::Ip));

    // Le site seul : c'est lui qui est lié.
    let fixture = Fixture::new().with(target(6, "web site", "http://10.0.0.50:8080/", "http"));
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(step(&steps, "web").action, Action::Link);
    assert_eq!(step(&steps, "web").target_id, Some(6));
}

#[test]
fn lagent_installe_dans_la_vm_est_reconnu_par_son_nom_dhote() {
    let mut agent = target(7, "Nextcloud server", "machine-id-7", "agent");
    agent.hostname = Some("nextcloud.lan".into());
    let fixture = Fixture::new().with(agent);
    let steps = fixture.plan(&[guest("101", "nextcloud", "pve1", &[])]);
    let vm = step(&steps, "nextcloud");
    assert_eq!((vm.action, vm.target_id), (Action::Link, Some(7)));
    assert_eq!(vm.matched_by, Some(MatchedBy::Agent));
}

#[test]
fn un_service_du_meme_nom_nest_pas_pris_pour_la_machine() {
    // Un site public nommé comme la VM n'est pas la VM : seul un moniteur de
    // machine se reconnaît au nom.
    let fixture = Fixture::new().with(target(8, "web", "https://web.example.com/", "http"));
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(step(&steps, "web").action, Action::Create);

    let fixture = Fixture::new().with(target(9, "web", "web.lab.lan", "ping"));
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(step(&steps, "web").action, Action::Link);
    assert_eq!(step(&steps, "web").matched_by, Some(MatchedBy::Name));
}

#[test]
fn deux_machines_possibles_ne_lient_ni_ne_creent_rien() {
    let fixture = Fixture::new().with(target(5, "db", "db.lab.lan", "ping")).with(target(
        6,
        "DB",
        "db.other.lan",
        "ping",
    ));
    let steps = fixture.plan(&[guest("100", "db", "pve1", &[])]);
    assert_eq!(step(&steps, "db").reason, Some(Reason::Ambiguous));
    assert_eq!(step(&steps, "db").action, Action::Skip);

    // Deux invités qui désignent le même moniteur : le second n'en a pas.
    let fixture = Fixture::new().with(target(5, "app", "app.lab.lan", "ping"));
    let mut twin = guest("101", "app", "pve1", &[]);
    twin.kind = ItemKind::Container;
    let steps = fixture.plan(&[guest("100", "app", "pve1", &[]), twin]);
    let actions: Vec<Action> = steps.iter().map(|s| s.action).collect();
    assert_eq!(actions, [Action::Link, Action::Skip]);
}

#[test]
fn la_vm_qui_est_le_parent_ou_son_ancetre_nest_pas_rattachee() {
    // L'appliance vCenter/PVE elle-même tourne dans le cluster.
    let fixture = Fixture::new();
    let steps = fixture.plan(&[guest("100", "pve1", "pve1", &[])]);
    assert_eq!(step(&steps, "pve1").reason, Some(Reason::RepresentedByParent));

    // Le pare-feu virtualisé par lequel on joint le cluster : le lier sous le
    // cluster fermerait une boucle.
    let mut fixture = Fixture::new().with(target(4, "opnsense", "10.0.0.1", "opnsense"));
    fixture.root.parent_id = Some(4);
    fixture.targets[0].parent_id = Some(4);
    let steps = fixture.plan(&[guest("102", "fw", "pve1", &["10.0.0.1"])]);
    assert_eq!(step(&steps, "fw").reason, Some(Reason::WouldLoop));
}

#[test]
fn un_enfant_connu_suit_sa_migration_sans_nouveau_moniteur() {
    let key = format!("{SCOPE}/guest/100");
    let mut fixture = Fixture::new()
        .with(Existing { parent_id: Some(20), ..target(30, "web", "10.0.0.50", "ping") })
        .with(target(20, "pve1", "pve1.lab.lan", "ping"))
        .with(target(21, "pve2", "pve2.lab.lan", "ping"));
    fixture.links = vec![
        Link { parent_set: Some(20), ..link(1, &key, Some(30), false) },
        node_link(2, "pve1", 20),
        node_link(3, "pve2", 21),
    ];
    let items = [node("pve1"), node("pve2"), guest("100", "web", "pve2", &["10.0.0.50"])];
    let steps = fixture.plan(&items);
    assert!(steps.iter().all(|s| s.action != Action::Create), "{steps:#?}");
    let web = step(&steps, "web");
    assert_eq!(web.action, Action::Update);
    assert_eq!(web.changes, ["parent"]);
    assert_eq!(web.parent_id, Some(21));
    assert_eq!(web.target_id, Some(30));

    // Un parent changé à la main n'est plus touché.
    fixture.targets.iter_mut().find(|t| t.id == 30).unwrap().parent_id = Some(1);
    let steps = fixture.plan(&items);
    assert_eq!(step(&steps, "web").action, Action::Keep);
}

#[test]
fn un_moniteur_supprime_a_la_main_nest_pas_recree() {
    let mut fixture = Fixture::new();
    fixture.links = vec![link(1, &format!("{SCOPE}/guest/100"), None, false)];
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(step(&steps, "web").reason, Some(Reason::Dismissed));
}

#[test]
fn un_moniteur_deja_lie_a_un_autre_enfant_nest_pas_partage() {
    let mut fixture = Fixture::new().with(target(5, "web", "10.0.0.50", "ping"));
    let other = link(1, "vsphere/target=9/vm/web", Some(5), true);
    fixture.links = vec![Link { source_id: Some(9), ..other }];
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(step(&steps, "web").reason, Some(Reason::LinkedElsewhere));

    // Celui d'un enfant disparu (VM recréée sous un autre VMID, même adresse)
    // passe au nouveau : toujours un seul moniteur.
    fixture.links[0].missing_since = Some(crate::db::timestamp(fixture.now - TimeDelta::days(30)));
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    let web = step(&steps, "web");
    assert_eq!((web.action, web.link_id), (Action::Link, Some(1)));
    assert_eq!(steps.len(), 1, "la ligne reprise n'est pas retirée : {steps:#?}");
}

#[test]
fn une_machine_recreee_dans_la_meme_passe_garde_son_moniteur() {
    // La VM 200 est supprimée et recréée en 201 avec la même adresse : le
    // moniteur passe à la nouvelle, l'ancienne ligne n'est pas retirée.
    let mut fixture = Fixture::new().with(target(30, "web", "10.0.0.50", "ping"));
    fixture.links = vec![link(1, &format!("{SCOPE}/guest/200"), Some(30), false)];
    let steps = fixture.plan(&[guest("201", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(steps.len(), 1, "{steps:#?}");
    assert_eq!((steps[0].action, steps[0].link_id), (Action::Link, Some(1)));
    assert!(!steps[0].adopted, "un moniteur créé ici le reste");
}

#[test]
fn un_disparu_est_marque_puis_retire_apres_le_delai_jamais_avant() {
    let mut fixture = Fixture::new().with(target(30, "old", "10.0.0.60", "ping")).with(target(
        31,
        "mine",
        "10.0.0.61",
        "ping",
    ));
    fixture.links = vec![
        link(1, &format!("{SCOPE}/guest/200"), Some(30), false),
        link(2, &format!("{SCOPE}/guest/201"), Some(31), true),
    ];
    let steps = fixture.plan(&[]);
    assert_eq!(steps.len(), 2);
    assert!(steps.iter().all(|s| s.action == Action::Missing && s.reason == Some(Reason::Gone)));
    assert!(steps[0].remove_after.is_some());

    // Marqués depuis six jours sur sept : toujours là.
    let six_days = crate::db::timestamp(fixture.now - TimeDelta::days(6));
    for link in &mut fixture.links {
        link.missing_since = Some(six_days.clone());
    }
    assert!(fixture.plan(&[]).iter().all(|s| s.action == Action::Missing));

    // Huit jours : le moniteur créé ici est supprimé, l'existant seulement délié.
    let eight_days = crate::db::timestamp(fixture.now - TimeDelta::days(8));
    for link in &mut fixture.links {
        link.missing_since = Some(eight_days.clone());
    }
    let steps = fixture.plan(&[]);
    assert_eq!(step(&steps, "").action, Action::Remove);
    let actions: Vec<Action> = steps.iter().map(|s| s.action).collect();
    assert_eq!(actions, [Action::Remove, Action::Release]);

    // Parent muet (injoignable) : personne ne disparaît.
    fixture.observed = false;
    assert!(fixture.plan(&[]).is_empty());
}

#[test]
fn un_enfant_ecarte_par_les_regles_suit_le_meme_chemin() {
    let mut fixture = Fixture::new().with(target(30, "web", "10.0.0.50", "ping"));
    fixture.links = vec![link(1, &format!("{SCOPE}/guest/100"), Some(30), false)];
    fixture.rules.exclude = vec!["web".into()];
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    assert_eq!(steps.len(), 1);
    assert_eq!((steps[0].action, steps[0].reason), (Action::Missing, Some(Reason::Excluded)));
}

#[test]
fn la_mac_relie_a_un_moniteur_ou_donne_une_adresse() {
    let mut tagged = target(5, "printer-vm", "printer.lab.lan", "snmp");
    tagged.mac = Some("bc:24:11:00:00:01".into());
    let fixture = Fixture::new().with(tagged);
    let mut vm = guest("100", "print", "pve1", &[]);
    vm.macs = vec!["bc:24:11:00:00:01".into()];
    let steps = fixture.plan(std::slice::from_ref(&vm));
    assert_eq!(step(&steps, "print").matched_by, Some(MatchedBy::Mac));

    let mut fixture = Fixture::new();
    fixture.neighbours.insert("bc:24:11:00:00:01".into(), vec!["10.0.0.77".parse().unwrap()]);
    let steps = fixture.plan(&[vm]);
    assert_eq!(step(&steps, "print").address.as_deref(), Some("10.0.0.77"));
}

#[test]
fn sans_adresse_ni_moniteur_existant_rien_nest_cree() {
    let fixture = Fixture::new();
    let steps = fixture.plan(&[guest("100", "quiet", "pve1", &[])]);
    assert_eq!(step(&steps, "quiet").reason, Some(Reason::NoAddress));

    let mut fixture = Fixture::new();
    fixture.rules.running_only = true;
    let mut stopped = guest("101", "off", "pve1", &["10.0.0.9"]);
    stopped.running = false;
    assert_eq!(step(&fixture.plan(&[stopped]), "off").reason, Some(Reason::Stopped));
}

#[test]
fn le_nom_dun_noeud_se_complete_du_domaine_du_parent() {
    assert_eq!(node_host("pve2", "https://pve1.lab.lan:8006/").as_deref(), Some("pve2.lab.lan"));
    assert_eq!(node_host("pve2", "https://10.0.0.11:8006").as_deref(), Some("pve2"));
    assert_eq!(node_host("esx1.corp.lan", "vc.lan").as_deref(), Some("esx1.corp.lan"));
    assert_eq!(node_host("10.0.0.22", "vc.lan").as_deref(), Some("10.0.0.22"));
    assert_eq!(node_host("bad name", "vc.lan"), None);
    assert_eq!(normalize_mac("BC-24-11-2A-3B-4C").as_deref(), Some("bc:24:11:2a:3b:4c"));
}

#[test]
fn un_enfant_dun_autre_parent_actif_nest_pas_dispute() {
    // Deux moniteurs du même cluster : l'enfant trouvé par le moniteur 2,
    // toujours actif, n'est pas déplacé par le moniteur 1.
    let key = format!("{SCOPE}/guest/100");
    let shared = Existing { parent_id: Some(2), ..target(30, "web", "10.0.0.50", "ping") };
    let mut fixture = Fixture::new().with(shared);
    fixture.active.insert(2);
    fixture.links = vec![Link { source_id: Some(2), ..link(1, &key, Some(30), false) }];
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    let web = step(&steps, "web");
    assert_eq!((web.action, web.take_over), (Action::Keep, false));

    // Le moniteur 2 désactivé : le moniteur 1 le reprend.
    fixture.active.remove(&2);
    let steps = fixture.plan(&[guest("100", "web", "pve1", &["10.0.0.50"])]);
    let web = step(&steps, "web");
    assert!(web.take_over);
    assert_eq!(web.changes, ["parent"]);
}

/// Un enfant d'un parent quelconque (vCenter, NAS) : clé, nature et nœud.
fn item(key: &str, kind: ItemKind, name: &str, node: Option<&str>, ips: &[&str]) -> Item {
    Item {
        key: key.into(),
        kind,
        name: name.into(),
        node: node.map(|n| n.rsplit('/').next().unwrap_or(n).to_string()),
        node_key: node.map(str::to_string),
        ips: ips.iter().map(|ip| ip.parse().unwrap()).collect(),
        macs: Vec::new(),
        tags: Vec::new(),
        running: true,
    }
}

#[test]
fn une_vm_vsphere_deplacee_par_vmotion_change_seulement_de_parent() {
    const VC: &str = "vsphere/target=1";
    let esx = |name: &str| item(&format!("{VC}/node/{name}"), ItemKind::Node, name, None, &[]);
    let web = |host: &str| {
        let node = format!("{VC}/node/{host}");
        item(&format!("{VC}/vm/web01"), ItemKind::Vm, "web01", Some(node.as_str()), &["10.0.0.70"])
    };
    let mut fixture = Fixture::new()
        .with(target(20, "esx1", "esx1.lab.lan", "ping"))
        .with(target(21, "esx2", "esx2.lab.lan", "ping"))
        .with(Existing { parent_id: Some(20), ..target(30, "web01", "10.0.0.70", "ping") });
    let node_link = |id: i64, name: &str, target: TargetId| Link {
        item_kind: "node".into(),
        ..link(id, &format!("{VC}/node/{name}"), Some(target), false)
    };
    fixture.links = vec![
        node_link(1, "esx1", 20),
        node_link(2, "esx2", 21),
        Link { parent_set: Some(20), ..link(3, &format!("{VC}/vm/web01"), Some(30), false) },
    ];
    let items = [esx("esx1"), esx("esx2"), web("esx2")];
    let steps = fixture.plan(&items);
    assert!(steps.iter().all(|s| s.action != Action::Create), "{steps:#?}");
    let vm = step(&steps, "web01");
    assert_eq!((vm.action, vm.target_id), (Action::Update, Some(30)));
    assert_eq!(vm.changes, ["parent"]);
    assert_eq!(vm.parent_id, Some(21));

    // Revenue sur esx1 (synchronisation suivante), rien d'autre ne change.
    fixture.targets.iter_mut().find(|t| t.id == 30).unwrap().parent_id = Some(21);
    fixture.links[2].parent_set = Some(21);
    let steps = fixture.plan(&[esx("esx1"), esx("esx2"), web("esx1")]);
    let vm = step(&steps, "web01");
    assert_eq!((vm.action, vm.parent_id), (Action::Update, Some(20)));
    assert_eq!(steps.len(), 3, "aucun disparu, aucun doublon : {steps:#?}");
}

#[test]
fn une_vm_vsphere_nouvelle_est_creee_sous_lesxi_cree_dans_la_meme_passe() {
    const VC: &str = "vsphere/target=1";
    let node = format!("{VC}/node/esx2.lab.lan");
    let items = [
        item(&node, ItemKind::Node, "esx2.lab.lan", None, &[]),
        item(&format!("{VC}/vm/db01"), ItemKind::Vm, "db01", Some(node.as_str()), &["10.0.0.71"]),
    ];
    let steps = Fixture::new().plan(&items);
    let esx = step(&steps, "esx2.lab.lan");
    assert_eq!((esx.action, esx.address.as_deref()), (Action::Create, Some("esx2.lab.lan")));
    let db = step(&steps, "db01");
    assert_eq!((db.action, db.address.as_deref()), (Action::Create, Some("10.0.0.71")));
    assert_eq!(db.parent_key.as_deref(), Some(node.as_str()));
}

#[test]
fn un_conteneur_de_nas_nest_lie_qua_un_moniteur_de_machine_jamais_cree() {
    // Un conteneur partage l'adresse du NAS : sans adresse propre, il n'est
    // jamais créé ; un moniteur de machine du même nom est lié, un site web
    // du même nom ne l'est pas.
    let mut fixture = Fixture::new().with(target(8, "plex", "https://plex.example.com/", "http"));
    fixture.root = target(1, "nas", "nas.lab.lan", "unraid");
    fixture.targets[0] = fixture.root.clone();
    let plex = item("unraid/target=1/container/plex", ItemKind::Container, "plex", None, &[]);
    let steps = fixture.plan(std::slice::from_ref(&plex));
    assert_eq!(step(&steps, "plex").reason, Some(Reason::NoAddress));

    let fixture = fixture.with(target(9, "plex", "plex.lab.lan", "ping"));
    let steps = fixture.plan(std::slice::from_ref(&plex));
    let linked = step(&steps, "plex");
    assert_eq!((linked.action, linked.target_id), (Action::Link, Some(9)));
    assert_eq!(linked.parent_id, Some(1));

    // Une VM et un conteneur du même nom sur le même NAS : deux clés, un seul
    // moniteur lié, l'autre ne le partage pas.
    let vm = item("unraid/target=1/vm/plex", ItemKind::Vm, "plex", None, &[]);
    let steps = fixture.plan(&[vm, plex]);
    let linked: Vec<_> = steps.iter().filter(|s| s.target_id == Some(9)).collect();
    assert_eq!(linked.iter().filter(|s| s.action == Action::Link).count(), 1, "{steps:#?}");
    assert!(steps.iter().all(|s| s.action != Action::Create));
}

#[test]
fn ladresse_du_nas_lui_meme_ne_cree_pas_de_double() {
    // Une machine du NAS qui rapporte l'adresse du NAS lui-même (pont mal
    // décrit) : c'est le parent, rien n'est créé ni lié.
    let mut fixture = Fixture::new();
    fixture.root = target(1, "nas", "10.0.0.5", "synology");
    fixture.targets[0] = fixture.root.clone();
    let app = item("synology/target=1/vm/dsm-vm", ItemKind::Vm, "dsm-vm", None, &["10.0.0.5"]);
    let steps = fixture.plan(&[app]);
    assert_eq!(step(&steps, "dsm-vm").reason, Some(Reason::RepresentedByParent));
}
