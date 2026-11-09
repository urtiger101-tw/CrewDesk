//! Post-handshake credential/catalog regression tests; no TLS or global profile.
use super::*;
use crate::net::client::store as credentials;
use crate::net::client::store::{Credentials, HubCertificateChanged};

struct TestDirectory(std::path::PathBuf);

impl TestDirectory {
    fn new() -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let counter = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "crewdesk-r12-review-{}-{stamp}-{counter}",
            std::process::id()
        ));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_machine() -> crate::remote::store::Machine {
    use crate::remote::store::{LanEndpoint, Machine, MachineKind};
    Machine {
        id: "m1".into(),
        label: "Hub".into(),
        destination: "192.168.1.12:7420".into(),
        binary: String::new(),
        socket: None,
        ssh_config: None,
        enabled: true,
        kind: MachineKind::Lan,
        lan: Some(LanEndpoint {
            host: "192.168.1.12".into(),
            port: 7420,
            hub_id: "ab".repeat(16),
        }),
    }
}

fn test_credentials(fingerprint_byte: &str, token_byte: &str) -> Credentials {
    Credentials {
        fingerprint: format!("sha256:{}", fingerprint_byte.repeat(32)),
        device_id: "cd".repeat(8),
        token: format!("cdt1_{}", token_byte.repeat(43)),
    }
}

#[test]
fn enable_preserves_the_cli_storage_permission_wrapper() -> Result<()> {
    let directory = TestDirectory::new()?;
    let blocker = directory.0.join("not-a-directory");
    std::fs::write(&blocker, "unchanged")?;
    let Err(error) = setup::enable(
        &blocker.join("lan"),
        &crate::net::server::LanConfig::default(),
    ) else {
        panic!("invalid LAN directory must fail before enabling the hub")
    };
    assert!(error.to_string().starts_with("LAN storage permissions: "));
    assert_eq!(std::fs::read_to_string(&blocker)?, "unchanged");
    assert!(!directory.0.join("cert.pem").exists());
    Ok(())
}

#[test]
fn cancellation_after_credentials_are_written_still_saves_the_machine() -> Result<()> {
    let directory = TestDirectory::new()?;
    let path = directory.0.join("machines.json");
    let lan = directory.0.join("lan");
    let machine = test_machine();
    let hub = machine.lan.as_ref().expect("LAN endpoint").hub_id.clone();
    let control = RemoteControl::default();
    join_and_save(&path, &control, |control| {
        // Reproduce a close racing with the successful credentials write, without TLS.
        crate::net::client::store::save_at(
            &lan,
            &hub,
            crate::net::client::store::Credentials {
                fingerprint: format!("sha256:{}", "ab".repeat(32)),
                device_id: "cd".repeat(8),
                token: format!("cdt1_{}", "a".repeat(43)),
            },
        )?;
        control.cancel();
        Ok(machine)
    })?;
    assert!(control.is_cancelled());
    assert!(crate::net::client::store::get_at(&lan, &hub).is_ok());
    let catalog = crate::remote::store::load(&path)?;
    assert_eq!(catalog.machines.len(), 1);
    assert_eq!(
        catalog.machines[0]
            .lan
            .as_ref()
            .expect("LAN endpoint")
            .hub_id,
        hub
    );
    Ok(())
}

#[test]
fn reconnect_with_matching_certificate_updates_the_saved_hub_without_duplicates() -> Result<()> {
    let directory = TestDirectory::new()?;
    let path = directory.0.join("machines.json");
    let lan = directory.0.join("lan");
    let mut first = test_machine();
    first.label = "My trusted hub".into();
    first.enabled = false;
    let hub = first.lan.as_ref().expect("LAN endpoint").hub_id.clone();
    let original = test_credentials("ab", "a");
    setup::save_join_credentials_at(&lan, &hub, original.clone())?;
    let first = crate::remote::save_lan_machine(&path, first, true)?;
    let before = serde_json::to_value(crate::remote::store::load(&path)?)?;
    let mut incoming = test_machine();
    incoming.label = "New hub name".into();
    incoming.destination = "192.168.2.34:7421".into();
    let endpoint = incoming.lan.as_mut().expect("LAN endpoint");
    endpoint.host = "192.168.2.34".into();
    endpoint.port = 7421;
    let mut renewed = test_credentials("ab", "b");
    renewed.device_id = "de".repeat(8);
    let control = RemoteControl::default();
    join_and_save(&path, &control, |_| {
        setup::save_join_credentials_at(&lan, &hub, renewed.clone())?;
        Ok(incoming.clone())
    })?;
    let catalog = crate::remote::store::load(&path)?;
    assert_eq!(catalog.machines.len(), 1);
    let saved = &catalog.machines[0];
    assert_eq!(saved.id, first.id);
    assert_eq!(saved.label, first.label);
    assert!(!saved.enabled);
    assert_eq!(saved.destination, incoming.destination);
    assert_eq!(saved.lan, incoming.lan);
    assert_eq!(catalog.machines, vec![saved.clone()]);
    assert_eq!(
        serde_json::to_value(&catalog)?["next_id"],
        before["next_id"]
    );
    let stored = credentials::get_at(&lan, &hub)?;
    assert_eq!(stored.fingerprint, original.fingerprint);
    assert_eq!(stored.device_id, renewed.device_id);
    assert_eq!(stored.token, renewed.token);
    Ok(())
}

#[test]
fn same_hub_with_different_certificate_changes_neither_credentials_nor_catalog() -> Result<()> {
    for gui in [false, true] {
        let directory = TestDirectory::new()?;
        let path = directory.0.join("machines.json");
        let lan = directory.0.join("lan");
        let mut first = test_machine();
        first.label = "My trusted hub".into();
        first.enabled = false;
        let hub = first.lan.as_ref().expect("LAN endpoint").hub_id.clone();
        let original = test_credentials("ab", "a");
        setup::save_join_credentials_at(&lan, &hub, original.clone())?;
        let first = crate::remote::save_lan_machine(&path, first, true)?;
        let before_credentials = std::fs::read(lan.join("client.json"))?;
        let before_catalog = std::fs::read(&path)?;
        let mut incoming = test_machine();
        incoming.label = "Impostor".into();
        incoming.destination = "192.168.2.34:7421".into();
        let endpoint = incoming.lan.as_mut().expect("LAN endpoint");
        endpoint.host = "192.168.2.34".into();
        endpoint.port = 7421;
        let pair = |_: &RemoteControl| -> Result<crate::remote::store::Machine> {
            // Exercise join's real post-handshake commit without changing TLS/pairing.
            setup::save_join_credentials_at(&lan, &hub, test_credentials("ef", "b"))?;
            Ok(incoming)
        };
        let control = RemoteControl::default();
        let result = if gui {
            join_and_save(&path, &control, pair)
        } else {
            pair(&control)
                .and_then(|machine| crate::remote::save_lan_machine(&path, machine, false))
                .map(|_| ())
        };
        let error = result.expect_err("a self-reported hub id must not replace a trusted pin");
        assert!(error.downcast_ref::<HubCertificateChanged>().is_some());
        assert_eq!(std::fs::read(lan.join("client.json"))?, before_credentials);
        assert_eq!(std::fs::read(&path)?, before_catalog);
        let stored = credentials::get_at(&lan, &hub)?;
        assert_eq!(stored.fingerprint, original.fingerprint);
        assert_eq!(stored.device_id, original.device_id);
        assert_eq!(stored.token, original.token);
        assert_eq!(crate::remote::store::load(&path)?.machines, vec![first]);
    }
    Ok(())
}

#[test]
fn join_credentials_rejects_a_different_stored_pin_without_writing() -> Result<()> {
    let directory = TestDirectory::new()?;
    let lan = directory.0.join("lan");
    let hub = "ab".repeat(16);
    assert!(credentials::find_at(&lan, &hub)?.is_none());
    assert!(!lan.join("client.json").exists());
    credentials::save_at(&lan, &hub, test_credentials("ab", "a"))?;
    let before = std::fs::read(lan.join("client.json"))?;
    // Exercise the exact pre-save check called by setup::join, not the raw store.
    let error = setup::save_join_credentials_at(&lan, &hub, test_credentials("ef", "b"))
        .expect_err("join must reject a different stored certificate before saving");
    assert!(error.downcast_ref::<HubCertificateChanged>().is_some());
    assert_eq!(std::fs::read(lan.join("client.json"))?, before);
    Ok(())
}

#[test]
fn join_credentials_propagates_invalid_storage_without_overwriting_it() -> Result<()> {
    let directory = TestDirectory::new()?;
    let lan = directory.0.join("lan");
    crate::net::devices::with_lan_lock(&lan, |locked| {
        locked.write_atomic("client.json", b"invalid registry")
    })?;
    let before = std::fs::read(lan.join("client.json"))?;
    let error =
        setup::save_join_credentials_at(&lan, &"ab".repeat(16), test_credentials("ab", "a"))
            .expect_err("invalid storage must not be treated as an unpaired hub");
    assert!(error.downcast_ref::<HubCertificateChanged>().is_none());
    assert!(error.to_string().contains("invalid client.json"));
    assert_eq!(std::fs::read(lan.join("client.json"))?, before);
    Ok(())
}

#[test]
fn certificate_change_has_fixed_bilingual_cli_and_typed_gui_messages() {
    let changed = HubCertificateChanged;
    assert_eq!(
        changed.to_string(),
        "The hub's certificate changed. Remove the machine first, then connect again. / 主機憑證已變更，請先移除此機器，再重新連線。"
    );
    let error = anyhow::Error::new(changed).context("untrusted fingerprint TLS 123456");
    assert_eq!(
        join_error(&error, false),
        "The hub's certificate changed. Remove the machine first, then connect again."
    );
    assert_eq!(
        join_error(&error, true),
        "主機憑證已變更，請先移除此機器，再重新連線。"
    );
}
