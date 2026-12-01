use super::*;

fn info(name: &str) -> TargetInfo {
    TargetInfo {
        name: name.to_string(),
        kind: "dummy".to_string(),
        enabled: true,
        probed: true,
        error: None,
    }
}

fn down(name: &str) -> TargetInfo {
    TargetInfo { error: Some("Timed out after 5s".to_string()), ..info(name) }
}

fn service(aggregation: Aggregation, min_ok: u32, components: &[i64]) -> ServiceDef {
    ServiceDef { aggregation, min_ok, components: components.to_vec() }
}

/// Un service `100` sur les moniteurs donnés, chacun avec son état.
fn snapshot(def: ServiceDef, monitors: Vec<(i64, TargetInfo)>) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let mut root = info("Mail");
    root.kind = KIND.to_string();
    snapshot.targets.insert(100, root);
    snapshot.services.insert(100, def);
    snapshot.targets.extend(monitors);
    snapshot
}

fn state_of(def: ServiceDef, monitors: Vec<(i64, TargetInfo)>) -> Node {
    evaluate(&snapshot(def, monitors), 100)
}

#[test]
fn all_needs_every_component() {
    let def = || service(Aggregation::All, 1, &[1, 2, 3]);
    let ok = state_of(def(), vec![(1, info("smtp")), (2, info("imap")), (3, info("web"))]);
    assert_eq!(ok.state, State::Ok);
    assert!(ok.reason.is_none());

    let broken = state_of(def(), vec![(1, info("smtp")), (2, down("imap")), (3, info("web"))]);
    assert_eq!(broken.state, State::Down);
    let reason = broken.reason.expect("a cause");
    assert!(reason.contains("1 of 3") && reason.contains("imap"), "{reason}");
}

#[test]
fn all_ignores_a_warning_but_worst_reports_it() {
    let alert = AlertInfo { name: "Disk full".to_string(), down: false };
    let mut with_alert = snapshot(
        service(Aggregation::All, 1, &[1, 2]),
        vec![(1, info("smtp")), (2, info("imap"))],
    );
    with_alert.alerts.insert(2, vec![alert]);
    assert_eq!(evaluate(&with_alert, 100).state, State::Ok);

    with_alert.services.insert(100, service(Aggregation::Worst, 1, &[1, 2]));
    let node = evaluate(&with_alert, 100);
    assert_eq!(node.state, State::Warning);
    assert!(node.reason.expect("a cause").contains("imap"));
    assert_eq!(node.children[1].state, State::Warning);
}

#[test]
fn at_least_degrades_above_the_threshold_and_fails_below() {
    let def = || service(Aggregation::AtLeast, 2, &[1, 2, 3]);
    let healthy = state_of(def(), vec![(1, info("a")), (2, info("b")), (3, info("c"))]);
    assert_eq!(healthy.state, State::Ok);

    let reduced = state_of(def(), vec![(1, info("a")), (2, info("b")), (3, down("c"))]);
    assert_eq!(reduced.state, State::Warning);
    assert!(reduced.reason.expect("a cause").contains("minimum of 2 still holds"));

    let failed = state_of(def(), vec![(1, info("a")), (2, down("b")), (3, down("c"))]);
    assert_eq!(failed.state, State::Down);
    assert!(failed.reason.expect("a cause").contains("Only 1 of 3"));
}

#[test]
fn a_firing_down_alert_makes_a_component_down() {
    let mut snap = snapshot(service(Aggregation::All, 1, &[1]), vec![(1, info("agent"))]);
    snap.alerts.insert(1, vec![AlertInfo { name: "Host down".to_string(), down: true }]);
    let node = evaluate(&snap, 100);
    assert_eq!(node.state, State::Down);
    assert_eq!(node.children[0].reason.as_deref(), Some("Alert: Host down."));
}

#[test]
fn unknown_and_paused_components_leave_the_calculation() {
    let mut never = info("never");
    never.probed = false;
    let mut paused = info("paused");
    paused.enabled = false;
    let node = state_of(
        service(Aggregation::All, 1, &[1, 2, 3]),
        vec![(1, info("ok")), (2, never), (3, paused)],
    );
    assert_eq!(node.state, State::Ok);
    assert_eq!(node.children[1].state, State::Unknown);
    assert_eq!(node.children[2].state, State::Paused);
    assert_eq!(node.health(), (1, 1));

    let mut config = info("config");
    config.error = Some("Invalid configuration: bad port".to_string());
    let node = state_of(service(Aggregation::All, 1, &[1]), vec![(1, config)]);
    assert_eq!(node.state, State::Unknown, "a configuration error is not an outage");
    assert!(verdict(&node).is_none());
}

fn nested() -> Snapshot {
    let mut snap = snapshot(
        service(Aggregation::All, 1, &[200, 1]),
        vec![(1, info("web")), (3, down("db")), (4, info("cache"))],
    );
    let mut inner = info("Storage");
    inner.kind = KIND.to_string();
    snap.targets.insert(200, inner);
    snap.services.insert(200, service(Aggregation::AtLeast, 1, &[3, 4]));
    snap
}

#[test]
fn services_nest() {
    let mut snap = nested();
    let node = evaluate(&snap, 100);
    assert_eq!(node.state, State::Ok, "the inner service still holds, the outer one ignores it");
    assert_eq!(node.children[0].state, State::Warning);
    assert_eq!(node.children[0].children.len(), 2);

    snap.targets.insert(4, down("cache"));
    let node = evaluate(&snap, 100);
    assert_eq!(node.state, State::Down);
    assert_eq!(node.children[0].state, State::Down);
    assert!(node.reason.expect("a cause").contains("Storage"));
}

#[test]
fn a_loop_in_a_damaged_base_is_cut_not_followed() {
    let mut snap = nested();
    snap.services.insert(200, service(Aggregation::All, 1, &[100]));
    let node = evaluate(&snap, 100);
    assert_eq!(node.children[0].children[0].state, State::Unknown);
}

#[test]
fn cycles_are_refused() {
    let mut services = HashMap::new();
    services.insert(200, service(Aggregation::All, 1, &[3]));
    services.insert(300, service(Aggregation::All, 1, &[200]));
    // 100 -> 300 -> 200 -> 3 : faire dépendre 200 de 100 boucle.
    services.insert(100, service(Aggregation::All, 1, &[300]));
    assert!(creates_cycle(200, &[100], &services));
    assert!(creates_cycle(100, &[100], &services), "a service cannot contain itself");
    assert!(!creates_cycle(100, &[200, 7], &services));
}

#[test]
fn the_tree_depth_is_bounded() {
    let mut services = HashMap::new();
    for level in 1..MAX_DEPTH as i64 {
        services.insert(level, service(Aggregation::All, 1, &[level + 1]));
    }
    // 1 -> 2 -> ... -> 7 -> 8 (moniteur) : sept niveaux de services.
    assert!(fits_depth(&[1], &services), "7 + 1 levels fit in {MAX_DEPTH}");
    services.insert(MAX_DEPTH as i64, service(Aggregation::All, 1, &[99]));
    assert!(!fits_depth(&[1], &services), "one more level does not");
    assert!(fits_depth(&[99], &services));
}

fn input() -> ServiceInput {
    ServiceInput {
        name: "  Mail  ".to_string(),
        description: String::new(),
        group: String::new(),
        aggregation: Aggregation::AtLeast,
        min_ok: 2,
        alert: true,
        components: vec![4, 5, 4],
    }
}

#[test]
fn input_is_normalised_and_checked() {
    let valid = input().validate().expect("valid");
    assert_eq!(valid.name, "Mail");
    assert_eq!(valid.components, vec![4, 5], "duplicates are dropped");

    let too_high = ServiceInput { min_ok: 3, ..input() };
    assert!(too_high.validate().is_err(), "3 of 2 components");
    let zero = ServiceInput { min_ok: 0, ..input() };
    assert!(zero.validate().is_err());
    let empty = ServiceInput { components: vec![], ..input() };
    assert!(empty.validate().is_err());
    let nameless = ServiceInput { name: "   ".to_string(), ..input() };
    assert!(nameless.validate().is_err());
    let many = ServiceInput { components: (1..=101).collect(), ..input() };
    assert!(many.validate().is_err());

    let all = ServiceInput { aggregation: Aggregation::All, min_ok: 9, ..input() };
    assert_eq!(all.validate().expect("valid").min_ok, 1, "the threshold only matters for at_least");
}

fn value_of(samples: &[Sample], metric: &str) -> Option<f64> {
    samples.iter().find(|s| s.metric == metric).map(|s| s.value)
}

#[test]
fn a_service_writes_a_probe_series_that_slos_understand() {
    let monitors = || vec![(1, info("a")), (2, down("b"))];
    let down_node = state_of(service(Aggregation::All, 1, &[1, 2]), monitors());
    let series = samples(&down_node, 0);
    assert_eq!(value_of(&series, "probe_success"), Some(0.0));
    assert_eq!(value_of(&series, "business_state"), Some(2.0));
    assert_eq!(value_of(&series, "business_components_total"), Some(2.0));
    assert_eq!(value_of(&series, "business_components_healthy"), Some(1.0));
    assert!(series.iter().all(|s| s.labels.get("probe").map(String::as_str) == Some("business")));
    let message = verdict(&down_node).expect("a verdict");
    assert!(crate::db::targets::error_means_service_down(&message), "{message}");

    let warning = state_of(service(Aggregation::AtLeast, 1, &[1, 2]), monitors());
    assert_eq!(warning.state, State::Warning);
    let series = samples(&warning, 0);
    assert_eq!(value_of(&series, "probe_success"), Some(1.0), "degraded still counts as available");
    assert_eq!(value_of(&series, "business_state"), Some(1.0));
    assert!(verdict(&warning).is_none());

    let mut unknown = info("a");
    unknown.probed = false;
    let node = state_of(service(Aggregation::All, 1, &[1]), vec![(1, unknown)]);
    let series = samples(&node, 0);
    assert_eq!(value_of(&series, "probe_success"), None, "no verdict, no availability point");
}
