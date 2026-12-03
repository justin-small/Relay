
#[test]
fn it_has_a_connection_test() {
    assert!(relay_core::Module::has_test(&relay_module_alert_events::AlertEvents::new()));
}
