//! Fixed LAN error messages, kept separate from dialog/job state handling.
use super::pick;

pub(super) fn hub_error(error: &anyhow::Error, zh: bool) -> String {
    let message = error.to_string();
    if message.starts_with("No private IPv4 address found")
        || message.starts_with("Cannot detect the LAN address")
    {
        return pick(
            zh,
            "No private IPv4 address found. Connect to a trusted LAN and try again.",
            "找不到私人 IPv4 位址，請連接可信任的區網後重試。",
        )
        .into();
    }
    if message == "Firewall permission request cancelled" {
        return pick(
            zh,
            "Firewall request cancelled. No rule was added.",
            "已取消防火牆權限要求，未新增規則。",
        )
        .into();
    }
    let prefix = pick(zh, "LAN setup failed", "區網設定失敗");
    // Hub jobs receive no connection string or pairing code as input. Keep
    // storage/ACL errors visible rather than silently repairing permissions.
    format!("{prefix}: {error:#}")
}

pub(super) fn join_error(error: &anyhow::Error, zh: bool) -> String {
    if let Some(changed) = error.downcast_ref::<crate::net::client::store::HubCertificateChanged>()
    {
        return changed.message(zh).into();
    }
    let message = format!("{error:#}").to_ascii_lowercase();
    let (en, chinese) = if message.contains("fingerprint") || message.contains("tls") {
        (
            "Certificate check failed. Get a new code directly from the trusted hub.",
            "憑證驗證失敗，請向可信任的主機取得新連線碼。",
        )
    } else if message.contains("authentication") || message.contains("pairing response") {
        (
            "Pairing was rejected or expired. Create a new connection code on the hub.",
            "配對遭拒或已過期，請在主機建立新的連線碼。",
        )
    } else if message.contains("catalog is full") {
        (
            "The machine list is full. Remove a machine before connecting.",
            "機器清單已滿，請先移除一台機器。",
        )
    } else if message.contains("duplicate machine id or label")
        || message.contains("machine label already exists")
    {
        (
            "Cannot save this machine. Resolve the duplicate machine label and try again.",
            "無法儲存機器，請先處理重複的機器名稱後重試。",
        )
    } else if error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
    }) || message.starts_with("unsafe acl at ")
        || message.starts_with("lan storage permissions: ")
        || message.starts_with("private storage must be owned by ")
    {
        (
            "Cannot save this machine. Check local storage permissions and try again.",
            "無法儲存機器，請檢查本機儲存權限後重試。",
        )
    } else {
        (
            "Cannot connect. Check the hub, LAN and firewall, then try a new code.",
            "無法連線，請檢查主機、區網及防火牆，再以新連線碼重試。",
        )
    };
    pick(zh, en, chinese).into()
}
