# Round 11 規格：crewdesk-hub（改名＋LAN＋profile）

作者：solution_architect（Sonnet，唯讀於原始碼）　日期：2026-11-09　base：`5fb168f`（feat/r11-hub-titlebar）
依據：`plan.md`（已核可：名稱 `crewdesk-hub`、TLS、v0.7.0）。本檔只管 C/D/E/F 四塊；標題列（A/B）另有規格。
狀態標記：**已驗證**＝本次讀碼或執行所見；**假設**＝未驗證，實作者須先證實再用。

## 0. 決策摘要（ADR 式，一行一決）

| # | 決策 | 理由／退路 |
|---|---|---|
| D1 | 主程式 `crewdesk-hub`；`crewdesk-cli` 為**第二個 `[[bin]]`**，指向獨立 3 行檔 `src/cli_alias.rs`（內容同 `src/main.rs`） | `src/main.rs` 僅 `crew::run()`（已驗證 3 行），多一個 bin 只多一次 link，不重編 lib。不用 argv0（沒有行為差異需判斷）、不用打包時複製（`cargo build` 的開發樹與 `CARGO_BIN_EXE_*` 測試都要別名）。不重用 `main.rs` 以免 cargo「同檔多 target」警告。退路：下一版刪該 `[[bin]]` 即可 |
| D2 | LAN 以**橋接代理**進入既有 server：hub 內 accept 執行緒完成 TLS＋認證後，用 `ipc::connect_named(&ipc::base_name())` 連本機 socket，雙向搬位元組 | `server.rs` 全程使用具體型別 `interprocess::local_socket::Stream`（`server.rs:1940`、`desktop_backend.rs:8,30,175`）；直接整合需把 handler 泛型化並碰 3300 行 `desktop_protocol.rs` 與 Windows `CancelIoEx`，風險高。代理只在 `server::run()` 加一行啟動鉤。代價：多一條本機管道＋一次複製，LAN 延遲可忽略 |
| D3 | GUI 連 LAN 亦走**用戶端本機中繼**（client 進程內開一個 `crewdesk-lan-<rand>.sock` 本機 listener → TLS 轉發） | `Backend` 只需把 `ipc::connect()` 換成 `ipc::connect_named(relay)`，`Stream`／`cancel()` 型別不動；CLI `--machine` 則直接 TLS，不經中繼 |
| D4 | TLS 後端選 **rustls 0.23.45＋ring 0.17.14**，不選 aws-lc-rs | 見 §2.1 |
| D5 | LAN 狀態與控制**全以檔案**（`<CREWDESK_HOME>/lan/*`），server 輪詢 mtime（1 s）熱載入，不新增 IPC 指令 | `lan enable/pair/revoke` 不需 server 重啟（重啟會殺 pane）；CLI 與 server 不用新協定。代價：1 s 撤銷延遲（可接受，撤銷時另強制斷線） |
| D6 | GUI 一視窗**一個作用中 hub**，視窗內持有 N 個 hub 連線（背景保持），以 `HubSet` 切換 | 最小可行；多 hub 並排畫面需改 `GuiState` 為多框，列為後續 |
| D7 | profile 存 `profiles.toml`（CLI 管理）＋ `config.toml` 的 `[[profiles]]`（手寫，唯讀），server 端解析，憑證／env 不離機 | `toml` crate 無保留註解的寫回，CLI 不改使用者手寫 `config.toml` |
| D8 | v1 的授權模型：**配對裝置＝本機使用者完整權限**（可 `pane run` ＝遠端執行任意命令） | 與 SSH 免密碼登入同級；範圍型 token（唯讀）列為後續（代理可檢 frame，§2.9） |

## 1. 改名 `crewdesk-cli` → `crewdesk-hub`

### 1.1 Cargo.toml（F 不直接改，交主控；見 §5）
```toml
default-run = "crewdesk-hub"
[[bin]] name = "crewdesk-hub"  path = "src/main.rs"
[[bin]] name = "crewdesk-cli"  path = "src/cli_alias.rs"   # 一版後移除
```
`src/cli_alias.rs`：`fn main() { crew::run(); }`。`[[bin]] crewdesk`（GUI）與 `crew`（守衛）不變。

### 1.2 `crewdesk-cli` 引用盤點（grep 已跑；`target/`、`vendor/`、`result_*.md` 排除）
| 區域 | 行／檔 | 分類 | 處置 |
|---|---|---|---|
| `Cargo.toml:5,29` | default-run、bin 名 | **must-change** | 見 1.1 |
| `src/brand.rs:243-247` `cli_executable()` | 在 exe 同目錄找 `crewdesk-cli(.exe)`，並要求 `file_name == candidate.file_name()`、旁邊要有 `crew(.exe)` 守衛（`brand.rs:234-270`） | **must-change**（行為） | 候選名改 `crewdesk-hub(.exe)`；**找不到時退而找 `crewdesk-cli(.exe)`**（舊封裝／swap 過渡）；其餘不變式（同目錄、regular file、守衛存在）原樣保留。`brand.rs:491` 的測試與 `test_package_bin` 一併更新 |
| `src/client.rs:50`、`remote/transport.rs:122`、`remote.rs:419`、`server.rs:485`、`pane_utf8.rs:26`、`plugins/mod.rs:360`、`desktop_backend.rs:581` | 皆呼叫 `cli_executable()` | **no-change** | 自動跟隨 |
| `src/remote.rs:124` `binary: "crewdesk-cli".into()` 與 `HELP`（`remote.rs:15`） | SSH 遠端機預設二進位名 | **keep-alias** | 預設**維持 `crewdesk-cli`**：遠端機可能仍是 0.6.x，只有舊名。文件寫明「遠端已升到 0.7 後可 `--binary crewdesk-hub`」。`remote/store.rs` 驗證不變 |
| `tests/*.rs`（8 檔 9 處 `env!("CARGO_BIN_EXE_crewdesk-cli")`：`common/mod.rs:7`、`client_nesting.rs:78,223`、`controller_cli.rs:9`、`luna_decision.rs:7`、`pane_host_lost.rs:145`、`pane_resume.rs:281`、`pane_utf8.rs:114`、`plugin_pane_path.rs:186`） | 測試找 bin | **must-change** | 改 `crewdesk-hub`。`pane_resume.rs:281` 複製 bin 成 `sigma`，`plugin_pane_path.rs:186` 由 bin 路徑推封裝目錄，改名後須同步斷言 |
| `src/legacy_guard.rs:3`、`scripts/package_crewdesk.ps1:94,148,152` | 守衛訊息、`Assert-FlatFiles` 清單、說明文字 | **must-change** | 守衛訊息改「Use crewdesk-hub instead」（並保留 crewdesk-cli 一句）；`Assert-FlatFiles` 改 `crewdesk.exe, crewdesk-hub.exe, crewdesk-cli.exe, crew.exe`（別名**一定要在封裝內**，agent 與腳本才不斷） |
| `scripts/swap-release-20261109.ps1:6,11` | 換 exe 腳本 | **must-change** | 新增 `crewdesk-hub.exe` 到處理清單；一次性腳本，改完另存新日期檔，不覆寫 |
| `installer/crewdesk/crewdesk.iss`、`.github/workflows/*` | **0 處**引用（已驗證）；iss 以 `PayloadDir\*` 遞迴打包 | **no-change** | 只需 `package_crewdesk.ps1` 把 hub 放進 payload；防火牆見 §2.10 |
| 使用者可見字串（`src/` 29 檔 163 行）：`i18n/catalog/cli.rs`（en＋zh 兩份，約 50 行）、`lib.rs:265-355,530-568`、`api/cli/{args,mod,pane_cmds}.rs`、`automation/*`、`collab/*`、`bridge.rs:13,138`、`doctor.rs:5`、`remote.rs`、`workspace.rs`、`worktree.rs`、`metadata.rs`、`integrations.rs`、`inbox/`、`plugins/` | usage、help | **should-change**（純字串） | F 以腳本逐檔取代 `crewdesk-cli` → `crewdesk-hub`（保留 `remote.rs:124` 與 `remote.rs` HELP 內的 `--binary …|crewdesk-cli` 預設說明）。**連動測試斷言必須同批**：`lib.rs:563,568`（`starts_with("crewdesk-cli - a cross-platform…")`）、`api/cli/tests.rs:43`。`lib.rs:349` `--version` 輸出改 `crewdesk-hub X` |
| `src/desktop_acme/chrome.rs:624-626`、`chrome_tests.rs:790-792` | 「Add machine」對話框三行 | **should-change** | **檔案屬 B**。F 不碰；B 在其 wave 內改為 `crewdesk-hub machine add HOST` ＋新增 `crewdesk-hub machine add lan://HOST:PORT` 一行，測試同改 |
| `src/desktop_reflow_tests.rs:21-43`、`host.rs:1028,1048`（`crewdesk-clipboard-*` 執行緒名） | 測試夾具字串／非二進位名 | **keep** | 不動 |
| `crewdesk-*.sock`、`CREWDESK_*`、`CREWDESK_HOME`、`tests/crewdesk_namespace.rs` | 品牌命名空間（`ipc.rs:12-60`、`brand.rs`） | **keep** | 不改。hub 沿用同一命名空間；`validate_base_name` 規則不放寬 |
| `skills/crewdesk/SKILL.md`（24 行）、`skills/crew/SKILL.md`、`README.md`、`README.en.md`、`docs/*.md`（11 檔 131 行）、`docs/design/`（6 檔） | 文件 | **docs** | F 改為 `crewdesk-hub`，各加一行「`crewdesk-cli` 為 0.7 相容別名，0.8 移除」。`docs/crewdesk-cli.md` → 新 `docs/crewdesk-hub.md`，舊檔留 3 行指標 |
| `docs/team/**`（45 檔 101 行）、`docs/design/inputs/*`（歷史設計輸入） | 歷史紀錄 | **keep** | 不改（歷史證據） |
| `agents/supervisor/AGENTS.md:27-31` | 4 行 agent 指令 | **docs（主控批准）** | 屬 supervisor 角色檔；列給主控決定，F 不自行改 |
| `CHANGELOG.md:19` | 歷史條目 | keep；新增 0.7.0 條目由主控寫 |

**執行中 agent 的相容性**：別名 exe 永存一版，舊指令（含 hook 內的 `crewdesk-cli pane report-agent`）不斷。別名不印棄用警告到 stderr（agent 常 `2>&1` 解析 JSON）；棄用僅記在 `--version`／文件。

### 1.3 F 的驗收
- `cargo build` 產出兩支 exe，`crewdesk-cli --version` ＝ `crewdesk-hub --version`（同版本字串 `crewdesk-hub 0.7.0`）。
- 於暫存 `CREWDESK_HOME`：`crewdesk-cli pane list` 與 `crewdesk-hub pane list` 對同一 daemon 輸出相同。
- `cli_executable()` 單元測試三態：只有 hub／只有 cli（舊封裝）／兩者皆無（錯誤訊息點名 `crewdesk-hub`）。
- 打包腳本 dry-run：payload 含四支 exe。

## 2. LAN 傳輸 `src/net/`

### 2.1 依賴選型（版本已查 crates.io，皆 ≥2 週、rust_version ≤1.88 < 1.96.1）
```toml
rustls   = { version = "=0.23.45", default-features = false, features = ["ring", "std", "tls12"] } # 2026-09-14；本機 cargo 快取已有
rcgen    = { version = "=0.14.10", default-features = false, features = ["crypto", "ring", "pem"] } # 2026-08-28
hmac     = "0.12.1"      # 與已有 sha2 0.10.9 同 digest 0.10
subtle   = "2.6.1"       # 常數時間比較（Cargo.lock 已有）
getrandom = "0.3.4"      # 2025-10-14；Cargo.lock 已有；token／配對碼亂數
```
- **ring 而非 aws-lc-rs**：`rustls` 預設為 `aws_lc_rs`（已查 feature 表），須 `default-features=false` 才不拖入。aws-lc-sys 在 Windows MSVC 常需 NASM／CMake、在 aarch64 Linux 交叉編需 cmake＋對應 C 工具鏈；ring 0.17.14 僅需 `cc`（MSVC 的 `cl`、Linux 的 `gcc`），兩目標皆可直接建置（**假設**：本機只裝了 x86_64-pc-windows-msvc target，aarch64 未實測，見 §6.3）。
- 因為關閉預設 provider，**所有 `ServerConfig`/`ClientConfig` 必須用 `builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))`**，否則執行時 panic「no process-level CryptoProvider」。
- 不引入 tokio；沿用本專案的 thread-per-connection。TLS 雙工見 §2.4。
- `rustls-pemfile` 已棄用：用 `rustls::pki_types::pem::PemObject`（`CertificateDer::from_pem_slice`、`PrivateKeyDer::from_pem_slice`）。
- 任何新依賴 Cargo.lock 變更由**主控**一次提交；`cargo +1.96.1 clippy --locked` 須綠。

### 2.2 檔案佈局（全在 `brand::paths()?.home.join("lan")`，由 `net::paths` 提供；不改 `brand.rs` 的 `RuntimePaths`）
| 檔 | 內容 | 寫入者 |
|---|---|---|
| `hub-id` | 16 byte 隨機 hex，首次產生，永不變 | C |
| `lan.toml` | `LanConfig`（enabled、listen、allow_cidrs、max_conns） | C（CLI） |
| `cert.pem` `key.pem` | 自簽 ECDSA P-256 憑證／私鑰，首次 `lan enable` 產生 | C |
| `devices.json` | `Vec<DeviceRecord>`（只存 token 的 SHA-256） | C（server 更新 last_seen，CLI 撤銷） |
| `pairing.json` | 進行中的 `PairingRecord`（至多一筆） | CLI 建立；server 扣次數／清除 |
| `client.json` | **用戶端**：每個 hub 的 pin 指紋、`device_id`、token | D |
所有寫入：寫 `*.tmp` 再 `rename`（沿用 `remote/store.rs:207` 手法）。Unix 以 `OpenOptions::mode(0o600)`；Windows 靠 `%APPDATA%\crewdesk` 的使用者 ACL（**假設**：繼承自設定檔目錄；後續可加 DPAPI）。`key.pem`、`client.json` 絕不進 log、`doctor` 輸出、`machine list --json`。

### 2.3 共用契約（主控先 commit；C、D 皆依賴）
```rust
// src/net/mod.rs
pub mod paths; pub mod proto; pub mod duplex;      // 主控寫
pub mod server; pub mod tls; pub mod devices; pub mod pairing; pub mod limits; pub mod cli; // C
pub mod client;                                     // D（client/mod.rs, client/verifier.rs, client/relay.rs, client/store.rs, client/pair.rs）

// src/net/paths.rs
pub fn lan_dir() -> anyhow::Result<std::path::PathBuf>;   // = crate::brand::paths()?.home.join("lan")

// src/net/proto.rs
pub const NET_PROTO: u32 = 1;
pub const MAX_HANDSHAKE_BYTES: usize = 4096;
pub const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
pub const PAIR_TTL_SECS: u64 = 300;
pub const PAIR_MAX_ATTEMPTS: u8 = 5;
pub const CAPS: &[&str] = &["frames-v1", "api", "grid", "profiles"];

#[derive(Serialize, Deserialize, Debug, Clone)] #[serde(deny_unknown_fields)]
pub struct ClientHello { pub proto: u32, pub client_name: String /*≤64、無控制字元*/, pub auth: Auth }
#[derive(Serialize, Deserialize, Debug, Clone)] #[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Auth {
    Token { device_id: String, token: String },
    Pair  { device_name: String, proof: String /* hex HMAC，見 2.6 */ },
}
#[derive(Serialize, Deserialize, Debug, Clone)] #[serde(deny_unknown_fields)]
pub struct ServerHello {
    pub proto: u32, pub hub_id: String, pub hub_name: String, pub caps: Vec<String>,
    pub result: HelloResult,
}
#[derive(Serialize, Deserialize, Debug, Clone)] #[serde(tag = "type", rename_all = "snake_case")]
pub enum HelloResult {
    Accepted { issued: Option<Issued> },          // issued 只在 Pair 成功時有值
    Rejected { code: RejectCode },
}
#[derive(Serialize, Deserialize, Debug, Clone)] pub struct Issued { pub device_id: String, pub token: String }
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)] #[serde(rename_all = "snake_case")]
pub enum RejectCode { BadVersion, Unauthorized, PairingFailed, RateLimited, Busy, Forbidden }
// Unauthorized 同時涵蓋「token 錯」與「已撤銷」，不給列舉 oracle。

pub fn fingerprint(cert_der: &[u8]) -> String;                 // "sha256:" + 64 hex 小寫
pub fn read_limited<T: DeserializeOwned>(r: &mut dyn Read, max: usize) -> io::Result<T>;
        // 同 proto::read_msg 的 u32-LE＋JSON，但上限 max（認證前用 MAX_HANDSHAKE_BYTES）
pub fn write_msg…（直接重用 crate::proto::write_msg）

// src/net/duplex.rs —— 主控親寫（C、D 同時依賴，不能互等）
/// 一條 rustls 連線拆成可跨執行緒的讀半與寫半。
pub fn split(conn: rustls::Connection, tcp: std::net::TcpStream) -> (TlsReader, TlsWriter);
pub struct TlsReader { /* Arc<Mutex<Connection>> + TcpStream 複本 */ }   // impl Read + Send
pub struct TlsWriter { … }                                                  // impl Write + Send
impl TlsReader { pub fn exporter(&self, label: &[u8]) -> io::Result<[u8; 32]>; pub fn peer_cert_sha256(&self) -> Option<String>; }
impl TlsWriter { pub fn shutdown(&self); }   // 送 close_notify 後 tcp.shutdown(Both)，供撤銷／逾時強斷
```
`duplex` 實作要點（防呆）：讀半在**鎖外**對 `tcp` 做阻塞 `read`，取得密文後才鎖 `Connection` 做 `read_tls → process_new_packets → reader().read`；寫半鎖內 `writer().write_all` 再 `write_tls` 到 `tcp` 複本；任何一方發現 `wants_write()`（握手尾、KeyUpdate、alert）也要刷出。握手由 `complete_io` 在 `split` 前完成。閒置時兩執行緒皆阻塞於 I/O，**零輪詢、零 idle CPU**（專案剛把 idle 從 63% 壓到 2.6%，不可倒退）。單元測試：loopback 上 1 MiB 雙向同時傳輸位元組一致；`shutdown()` 令對端讀回 EOF。

### 2.4 握手與 frame 流程
```
TCP accept → (來源 IP 檢查 allow_cidrs；超 max_conns → 關閉) → TLS 握手（server 自簽憑證，無 client cert）
→ C→S ClientHello（≤4 KiB，5 s 逾時）→ S→C ServerHello
→ Accepted 後：之後的位元組**完全不再解讀**，hub 與 client 各自把它當成「本機 socket 的延伸」：
  C→S 第一個 frame 即既有 `ClientMsg::Hello(Command::…)`（src/proto.rs:56-60），GUI 為 `AttachGrid`，CLI 為 `Command::Api`。
```
- 既有 frame（u32-LE 長度＋JSON，64 MiB 上限；`proto.rs:80-90`、`proto/hello.rs:9-15`）**完全不改**。`ServerHello.proto` 與 `caps` 讓未來協定可協商；`NET_PROTO` 不符回 `BadVersion`。
- 連線生命：任一方 EOF／錯誤 → 兩端都關；hub 端另有「撤銷旗標」`Arc<AtomicBool>`（§2.8）。
- **TLS 設定**：僅 TLS1.3＋1.2（`tls12` feature 為相容 Armbian 舊用戶端；若要最嚴，C 可只開 1.3，測試證實後決定）；ALPN `"crewdesk-hub/1"`，ALPN 不符即拒絕（擋誤連 HTTPS 掃描）；憑證有效 10 年，SAN 含 `localhost`、hostname、listen IP；用戶端**不驗 SAN／鏈**，只驗 pin（§2.5）。

### 2.5 憑證與 pinning（TOFU）
- C：`tls::ensure_identity() -> (Vec<CertificateDer>, PrivateKeyDer, String /*fingerprint*/)`；不存在才以 `rcgen::generate_simple_self_signed` 產 ECDSA P-256（ring 可生成），存 PEM。`lan rotate-cert` 可重產（所有 pin 失效，須重新 `machine pair`；v1 可後做，但 `lan status` 必須顯示指紋）。
- D：自訂 `ServerCertVerifier`（`ClientConfig::builder_with_provider(..).dangerous().with_custom_certificate_verifier(..)`）：
  1. 有 pin：`sha256(end_entity)` 與 pin **常數時間**比對，不符 → 硬失敗，錯誤訊息「hub 指紋已變，可能遭中間人；若確為重裝請 `machine pair` 重新配對」，**不自動改 pin**。
  2. 無 pin（僅配對流程）：記下指紋回傳給呼叫端，由 UI／旗標確認（§2.6）。
  3. 簽章驗證必須呼叫 `rustls::crypto::verify_tls12_signature`／`verify_tls13_signature`（用 provider 的 `signature_verification_algorithms`），不可回傳「一律 OK」。

### 2.6 配對流程（6 碼、5 分鐘）
Hub 端 `crewdesk-hub lan pair`：
1. 要求 `lan.toml.enabled`；以 `getrandom`＋拒絕取樣產 6 位數字（0–999999，補零，避免 modulo bias）。
2. 寫 `pairing.json`：`{code, expires_unix = now+300, attempts_left = 5}`（舊的覆蓋）。HMAC 需明文金鑰，故存明文；檔案權限同 §2.2、5 分鐘後或成功／次數用盡即刪。
3. 螢幕顯示：`Pairing code: 123456 (valid 5 min)`、`Hub fingerprint: sha256:ab12…`（**完整指紋**）、hub 名與可連位址。

Client 端 `crewdesk-hub machine add lan://HOST:PORT [--label L] [--code 123456|--code -] [--fingerprint sha256:…]`：
1. 連 TLS，取得 hub 指紋；若未用 `--fingerprint`，**印出指紋並要求人工比對 hub 螢幕**（互動 `[y/N]`；非互動環境必須給 `--fingerprint`，否則失敗）— 這是 TOFU 唯一的人為驗證點，也擋住「冒名 hub 騙取配對碼」。`--code -` 從 stdin 讀（避免進程列表看到碼）。
2. 送 `Auth::Pair { device_name, proof }`，
   `proof = hex(HMAC-SHA256(key = code_ascii, msg = "crewdesk-pair-v1" ‖ tls_exporter(label="crewdesk-pair", 32B) ‖ device_name))`。
   exporter 綁定 TLS session：中繼者換了 TLS 通道，proof 即對不上；碼不以明文上線。
3. Hub 驗證：先查 `pairing.json` 存在且未逾時 → 重算 HMAC → `subtle::ConstantTimeEq` 比對。**每次嘗試（無論成敗）`attempts_left -= 1`**；歸零或逾時即刪除記錄並回 `PairingFailed`；回應不區分「碼錯／逾時／無配對」（同一 code `PairingFailed`）。
4. 成功：隨機 32 byte token（`getrandom`）→ 對外表示 `cdt1_` ＋ base64url 無 padding（43 字）；`device_id` ＝ 8 byte 隨機 hex；hub 存 `token_sha256`（高熵 token，單次 SHA-256 即可，免慢 KDF）；在 `Accepted.issued` 回傳**唯一一次**明文；刪除 `pairing.json`。
5. Client 存 `client.json`（pin、device_id、token，檔權限同上），並在 `machines.json` 加一筆 kind=`lan`（§3）。token **不**寫入 `machines.json`、不印出、不進 argv。

### 2.7 之後的連線認證與限流
- `Auth::Token`：用 `device_id` 找記錄 → `token_sha256` 與 `sha256(token)` **常數時間**比對；找不到記錄也要做一次假比對（等時）；一律回 `Unauthorized`。
- 限流（C 的 `limits.rs`，全記憶體）：
  - 每來源 IP：60 s 內認證失敗（含配對失敗）≥5 → 封鎖 5 分鐘（`RateLimited`，且不再處理 hello，直接關閉）。
  - 同時未認證連線 ≤16；已認證 ≤ `max_conns`（預設 32）；超過回 `Busy`。
  - 握手 5 s 逾時；hello ≤4 KiB；ALPN 不符即斷。
  - 來源位址須在 `allow_cidrs`（預設：127.0.0.0/8、10/8、172.16/12、192.168/16、169.254/16、::1、fc00::/7、fe80::/10）；否則直接關閉，不回任何位元組（`Forbidden` 僅記 log）。
- **log 規則**（用 `crate::log!`）：可記 `device_id`、來源 IP、結果代碼、hub_id；**禁止**記 token、配對碼、proof、私鑰、hello 原文。測試必須斷言 log 檔不含已發出的 token／碼（見 §6）。

### 2.8 撤銷與裝置管理
`crewdesk-hub lan <cmd>`（C，`net/cli.rs`，由 `lib.rs` 的 `"lan"` 分派到 `net::cli::run(&args[1..]) -> Result<i32>`）：
| 指令 | 行為 |
|---|---|
| `lan enable --listen ADDR [--allow-cidr CIDR]… [--max-conns N]` | 驗證 ADDR（`SocketAddr`，拒絕埠 0）；確保憑證；寫 `lan.toml{enabled=true}`；以 `client::connect(true, …)` 確保 daemon 在跑（不重啟）；印出指紋、位址、Windows 防火牆建議指令（§2.10） |
| `lan disable` | 寫 `enabled=false`；server 於 1 s 內關 listener **並斷開所有 LAN 連線**；憑證、裝置保留 |
| `lan status [--json]` | enabled、listen、指紋、已連線數、裝置數、是否有進行中配對（不顯示碼） |
| `lan pair` | §2.6 |
| `lan devices [--json]` | `device_id`、name、created、last_seen、last_ip；**不含 token／hash** |
| `lan revoke DEVICE_ID\|NAME` | 從 `devices.json` 刪除；server 偵測後對該 `device_id` 的所有連線呼叫 `TlsWriter::shutdown()` |
Server 端 `ServerHandle` 內每條已認證連線登記 `(device_id, Arc<AtomicBool> kill)`；輪詢執行緒每 1 s 檢查 `lan.toml`／`devices.json`／`pairing.json` 的 mtime，變更則重載：位址變更→重綁；裝置不在清單→kill。

### 2.9 server 側橋接（C）
- 進入點：`server::run()`（`server.rs:2192`）在 `ipc::listen()`（`:2195`）成功後加**一行** `let _lan = crate::net::server::start(crate::ipc::base_name());`（主控整合；回傳 `Option<ServerHandle>`，`Drop` 時停 listener）。`start` 絕不 panic、`enabled=false` 時只起輪詢執行緒（無 socket）。
- 每條連線一個執行緒：TLS→hello→認證→`ipc::connect_named(&local_base)`（失敗則 `Busy`）→ 兩條搬運：
  `TlsReader → local writer`、`local reader → TlsWriter`，各自 8 KiB 緩衝，任一方結束則 `shutdown` 兩邊。`interprocess::Stream::split()` 的用法同 `client.rs:130`。
- **Windows 管道注意**：`ipc.rs` 的測試註解指出 busy pipe 的 connect 會無限等待；代理連本機管道時須用現有的「探測逾時」手法（執行緒＋`recv_timeout`），逾時回 `Busy`，不可卡住 accept 迴圈。
- 之後的強化（非 v1）：代理可檢視 frame 實施 per-device 範圍（唯讀＝只放行 `Command::Api` 的讀取類 Request／`AttachGrid` 禁輸入）。因 §0 D8，v1 不做，但 hello 的 `caps`、`devices.json` 預留 `scope` 欄位（`#[serde(default)] scope: String`，v1 固定 `"full"`）。

### 2.10 防火牆與預設
預設關閉：`lan.toml` 不存在＝disabled；`lan enable` 前**不綁任何 socket**。Windows：installer 不自動開洞；`lan enable` 印出
`netsh advfirewall firewall add rule name="CrewDesk Hub" dir=in action=allow program="<path>\crewdesk-hub.exe" profile=private protocol=TCP localport=PORT`，供主人以系統管理員自行執行；F 在 `docs/crewdesk-hub.md` 與 installer 完成頁說明（`.iss` 可加一個**預設不勾**的任務僅顯示說明，不執行）。`lan enable` 對 `0.0.0.0`／`::` 加警語並要求 `--allow-cidr` 維持預設私網。

### 2.11 威脅模型（短）
| 威脅 | 緩解 | 殘餘風險 |
|---|---|---|
| LAN 竊聽／竄改 | TLS1.3/1.2 (ring)，ALPN | 無 |
| 冒名 hub／MITM | pin（首次 TOFU＋人工比對完整指紋）；配對 proof 綁 TLS exporter | 使用者未比對指紋即確認 → 可被首連 MITM；非互動必須給 `--fingerprint` |
| 暴力猜配對碼 | 6 碼＋5 次／5 分鐘／IP 封鎖 | LAN 內攻擊者可燒掉 5 次造成 DoS（重新 `lan pair` 即可） |
| 竊取 hub 磁碟檔 | 只存 token hash；`key.pem` 0600／使用者 ACL | 取得 `key.pem` 者可冒名 hub（重產憑證＋重配對） |
| 竊取 client token | `client.json` 0600；撤銷可用 | 取得者＝該裝置完整權限（D8） |
| 已配對裝置濫用 | 撤銷 1 s 內強斷；`devices` 顯示 last_seen/ip | v1 無唯讀範圍 |
| 掃描／洪水 | allow_cidrs、未認證 ≤16、5 s 逾時、hello ≤4 KiB | 單 IP 持續洪水只消耗 16 個執行緒 |
| log 洩密 | 規則＋測試斷言 | — |
| 時序側通道 | `subtle`、假比對 | — |

## 3. 用戶端：machine kind `lan`、`--machine` 路由

### 3.1 `src/remote/store.rs`（D 擁有）資料模型
現況：`Machine` 為 `deny_unknown_fields`，欄位 `destination`/`binary` 必填且驗證嚴（`store.rs:14-60`）；`Catalog.version` 必為 1（`:92-106`）。
```rust
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MachineKind { #[default] Ssh, Lan }

pub struct Machine {            // 既有欄位不動
    …,
    #[serde(default)] pub kind: MachineKind,                       // 舊檔缺欄位＝Ssh
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan: Option<LanEndpoint>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)] #[serde(deny_unknown_fields)]
pub struct LanEndpoint { pub host: String, pub port: u16, pub hub_id: String }
```
- `kind==Lan` 時：`destination` ＝ `"host:port"`（顯示用）、`binary` ＝ `""`、`socket` 必須 None、`ssh_config` 必須 None；`validate()` 依 kind 分支（lan 跳過 SSH destination／binary 檢查，改驗 host：合法主機名或 IP 字面值、非空、≤255、port 1–65535、`hub_id` 為 32 hex）。pin／device_id／token **不在此檔**，在 `net::client::store`（`client.json`，以 `hub_id` 為鍵）。
- 相容：只有存在 lan 機器時才寫 `version: 2`，否則維持 1；載入接受 1|2。舊版 binary 讀到 v2 會拒絕（明確錯誤，不損檔）— 記入 CHANGELOG「降級前先 `machine remove` LAN 機器」。`MAX_MACHINES` 仍 32。
- `crewdesk-hub machine add lan://HOST:PORT [--label L] [--code …] [--fingerprint …]`：`remote.rs` 的 `machine_cli "add"` 分支（`remote.rs:~115`）偵測前綴 `lan://` → 呼叫 `net::client::pair::run(..)`（§2.6）→ 成功才 `Catalog::add`。`machine list` 顯示 kind 欄；`machine status/probe/reconnect` 經 `transport::remote(summary=true)` 走 LAN（見下）；`machine rename/enable/disable/remove` 照舊（`remove` 同時刪 `client.json` 對應 hub 的憑證）。`machine attach`（TUI）對 lan **v1 不支援**，回明確錯誤並指向桌面版。

### 3.2 `--machine` 路由
`remote.rs:route()`（`:80-96`）已先用 `api::cli::parse` 驗證再 `transport::remote(machine, rest, false, duration)`。D 在 `transport::remote`（`remote/transport.rs:99`）與其 `Budget` 參數保持**簽章不變**，入口加分派：
```rust
match machine.kind { MachineKind::Ssh => /* 現有 */, MachineKind::Lan => crate::net::client::remote(machine, args, summary, budget) }
```
`net::client::remote(machine: &Machine, args: &[String], summary: bool, budget: impl Into<Budget>) -> anyhow::Result<serde_json::Value>`：
連 TCP（`budget` 逾時）→ TLS（pin 驗證）→ `Auth::Token` → `Accepted` → `write_msg(ClientMsg::Hello(Command::Api(req)))`，`req = summary ? Request::FederationSnapshot : api::cli::parse(args, None)`（不繼承本機 pane id，同 `transport.rs:324` 註解）→ 讀 `ServerMsg::Api(result)`，轉成與 `transport::serve()`（`:130-150`）相同的 `Value`／錯誤封套。上限沿用 `MAX_REQUEST`/`MAX_OUTPUT`；`Budget::cancel()` 需能中止（關 socket）。`federation`、儀表板（`remote/dashboard.rs`）因為只呼叫 `transport::remote`，自動可混合 SSH 與 LAN 機器。

### 3.3 GUI 多連線（D：`desktop_backend.rs`、新檔 `desktop_hubs.rs`、`src/net/client/relay.rs`）
現況：一視窗一個 `Backend`（`lib.rs:80`）→ 一條 `Stream`（`desktop_backend.rs:30,616`，`api_call` 於 `:228` 每次開新連線）；`Shell::new(Box<dyn DesktopBackend>, zh)`（`desktop_acme/mod.rs:43`）。
**決策（D6）**：視窗持有 `HubSet`（實作 `DesktopBackend`），內含 N 個 `Backend`，同一時間**僅一個作用中**；其餘在背景維持連線並持續 `poll`（切換時畫面立即有最新框）。
```rust
// src/desktop_model.rs（主控先 commit，純新增，不動既有變體）
pub type HubId = String;                                   // "local" 或 machine id "m3"
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo { pub id: HubId, pub label: String, pub lan: bool, pub connection: ConnectionState, pub profiles: Vec<String> }
// GuiState 新增： pub hubs: Vec<HubInfo>, pub active_hub: HubId,   （Default 為空與 "local"）
// GuiAction 新增： SwitchHub { hub: HubId }, NewPaneWith { profile: Option<String> }, NewTabWith { profile: Option<String> }, RefreshHubs
// 舊的 NewPane / NewTab 單元變體保留不動（等同 profile=None），避免全專案 match 連鎖破壞。

// src/desktop_backend.rs（D）
pub enum HubTarget { Local, Lan { machine_id: String } }
impl Backend { pub fn with_target(target: HubTarget, source: Option<Arc<dyn SessionSource>>) -> anyhow::Result<Self>; } // new()/with_sessions() 轉呼叫 Local
// src/client.rs（D 僅加一函式，不動 connect）
pub fn connect_to(target: &HubTarget, start: bool, lang: Lang) -> Result<Stream>;  // Local→connect(); Lan→ipc::connect_named(&net::client::relay::endpoint(machine_id)?)

// src/desktop_hubs.rs（D）
pub struct HubSet { /* Vec<(HubInfo, Backend)>, active */ }
impl DesktopBackend for HubSet { /* poll: 輪詢全部，回傳作用中 hub 的最新 GuiState 並填 hubs/active_hub；send: 轉給作用中；SwitchHub/RefreshHubs 在此處理 */ }
```
- `relay::endpoint(machine_id)`：行程內單例，首次為該機器開本機 listener（名稱 `crewdesk-lan-<machine>-<pid>-<16 隨機 hex>.sock`，符合 `ipc::validate_base_name`，`ipc.rs:45-58`）；每接受一條本機連線就新建一條 TLS 連線（含 `Auth::Token`）並雙向搬運（§2.9 同款邏輯）。TLS／認證失敗 → 關閉本機連線，`Backend` 以現有的 `disconnected()`（`desktop_backend.rs:149`）呈現 `ConnectionState::Disconnected`／`Unavailable`。
- `Backend` 內 `cancel()`（Windows `CancelIoEx`，`:173`）對 relay 的本機管道仍適用，無需改動。
- `lib.rs:80` `desktop_run`：改為建 `HubSet`（本機 + 目錄中 `enabled` 的 lan 機器），失敗的 LAN 機器以 `Unavailable` 顯示，不阻擋啟動。這是主控整合點（lib.rs 為共用檔）。
- 主機徽章／`▾` 下拉由 B 讀 `GuiState.hubs`（`profiles` 即各 hub 可選 profile 名）。profile 清單由 `Request::ProfileList` 取得（§4.4），hub 連上後一次、之後 `RefreshHubs` 時更新。
- 風險與限制（寫入 CHANGELOG）：每個 LAN hub 一組背景連線＋索引；索引（`IndexWorker`）仍只涵蓋本機 session 檔，LAN hub 的 recent 列為空（v1）。

## 4. Agent profile

### 4.1 設計與 schema（E 擁有 `src/profile.rs`、`src/profile/cli.rs`）
```toml
# config.toml（手寫，唯讀）或 profiles.toml（CLI 管理，路徑 = brand::paths()?.home/"profiles.toml"）
[[profiles]]
name = "codex-work"                 # ^[a-z0-9][a-z0-9_-]{0,31}$
command = "codex"                   # 必填，非空，無控制字元，≤1024
args = ["--model", "gpt-6.1-sol"]   # 選填，每個 ≤1024，總數 ≤64
env = { CODEX_HOME = "D:/agents/codex-work" }   # 選填，≤32 鍵
cwd = "D:/work"                     # 選填，必須絕對路徑
description = "工作帳號"             # 選填 ≤160
```
- `config.rs`：`Config` 加一欄 `#[serde(default)] pub profiles: Vec<crate::profile::AgentProfile>`（`config.rs:69` struct、`Default` 在 `:140`；`load_from` 末尾 `:273-290` 呼叫 `profile::validate_all`）。`Config` 為 `#[serde(default)]` 但**非** deny_unknown_fields，舊 binary 讀新 config 不破。
- `profile::load_all(cfg: &Config) -> Result<Vec<Loaded>, ApiError>`：合併 `config.toml` 與 `profiles.toml`；名稱重複 → 錯誤（點名兩個來源）；`Loaded { profile, source: Source::{Config, Managed} }`。`profiles.toml` 每次 spawn 時重讀（熱載入，免重啟 daemon）；`st.cfg.profiles` 則隨 `source-file` 重載。
- **驗證**（`AgentProfile::validate`）：`name` 規則；`env` 沿用 `workspace::validate_env`（`workspace.rs:163`：鍵 `[A-Za-z_][A-Za-z0-9_]*`、禁 `CREWDESK*`／遺留 `TMUXLIKE*`／`CREW*`、Windows 大小寫去重）；值無 NUL；`cwd` 絕對；`command` 不得含換行。找不到可執行檔只**警告**（`profile add` 印「未在 PATH 找到」），不拒絕（可能是 shell 別名／遠端才有）。
- **Windows 重要限制（已驗證）**：`server.rs:531-536` 在套用使用者 env **之後**強制 `USERPROFILE`＝OS 設定檔，`brand.rs:119-133` 並拒絕被重導的 USERPROFILE。因此 profile 的 `env` 若含 `USERPROFILE` 會被覆蓋且驗證應直接拒絕（E 在 `validate` 加此規則並給出提示：改用各工具自己的 *_HOME 變數）。`HOME` 在 Windows 通常無效，在 Linux hub（Armbian）則有效。

### 4.2 CLI（`crewdesk-hub profile …`，`lib.rs` 分派 `"profile" => profile::cli::run(&args[1..])`）
| 指令 | 行為 |
|---|---|
| `profile add NAME --command CMD [--arg A]… [--env K=V]… [--cwd DIR] [--description T]` | 驗證後寫入 `profiles.toml`（tmp＋rename，Unix 0600）；已存在則報錯，`--force` 才覆蓋；名稱與 `config.toml` 重複則拒絕 |
| `profile list [--json]` | 列 `name/command/args/cwd/description/source` 與 **env 的鍵名（不顯示值）** |
| `profile remove NAME` | 只能刪 `Managed` 來源；`Config` 來源回「請編輯 config.toml」 |
| `--machine X profile list` | 走 `Request::ProfileList`（§4.4），只回 `name/description/command`（**無 args／env／cwd**），供 GUI 下拉與遠端查詢；add／remove 不支援遠端（憑證與路徑只在 hub 本機設定） |
`profile.env` 可能含金鑰（`OPENAI_API_KEY`）：文件與 `profile add` 輸出建議改用「隔離目錄」而非金鑰；`list`／`doctor`／log／ProfileList 絕不輸出 env 值。

### 4.3 建立 pane／tab 時的 `--profile`
現有路徑（皆已讀）：
- CLI→`Request::WorkspaceCreate{name,cwd,env,command,focus}`、`TabCreate{…,env,command,focus,current}`（`workspace.rs:49-87`，處理在 `:481-580`）、`PaneSplit{pane,direction,ratio,cwd,focus,command}`（`api/mod.rs:125`，處理在 `api/pane/layout.rs:109-150`）。
- 啟動器：`server/model.rs:13` `Launch{env, shell}` → `new_tab`（`server.rs:~830`）→ `spawn_pane_with_shell`（`:462`；使用者 env 於 `:520` 之後的 `pane_user_env` 套用）。`split_pane` 目前**沒有 env 參數**（`SplitOptions{ratio,cwd,focus,shell}`，`server.rs:101-108`）。
- GUI 新窗格／分頁：`GridAction::NewPane{pane_id}`／`NewTab{workspace_id}`（`desktop_protocol.rs:674-679`，處理 `server/desktop.rs:1690-1745`），協定刻意「不接受任意命令或程式」。

改動（E；`profile` 以**名稱**傳遞，server 端解析，用戶端永遠看不到 env／command）：
1. 契約（主控先 commit，機械式）：
   ```rust
   // api::Request 新增 ProfileList；workspace::Request::{WorkspaceCreate,TabCreate} 與 api::Request::PaneSplit 各加
   #[serde(default)] profile: Option<String>,
   // desktop_protocol::GridAction::{NewPane,NewTab} 各加（相容舊 client）
   #[serde(default, skip_serializing_if = "Option::is_none")] profile: Option<String>,
   // GridCapabilities 字串新增 "profile"（desktop_backend.rs:~640 optional_capabilities）
   // server::SplitOptions 新增 pub env: BTreeMap<String,String>, pub profile: Option<String>
   ```
   所有既有建構點（`api/cli/*.rs`、`desktop_protocol.rs:3135-3136` 測試、`desktop_backend.rs:904-914`）一併補 `profile: None`。
2. `profile::resolve(st: &State, name: &str, explicit_env: BTreeMap<String,String>, explicit_command: Option<&str>, explicit_cwd: Option<String>) -> Result<Resolved, ApiError>`：
   `Resolved { env, command: String, cwd: Option<String>, profile: String }`；`--command` 與 `--profile` **互斥**（`ApiError::invalid`）；env 合併順序：profile.env ← 顯式 `--env` 覆蓋；cwd 順序：顯式 > profile.cwd > 工作區 cwd；未知名稱 → `ApiError::new("profile_not_found", …)`（列出可用名稱，不列 env）。
   `command` 字串由 `Profile::command_line(ShellKind)` 組：`ShellKind::PowerShell` → `& 'cmd' 'a1' 'a2'`（單引號加倍）；`Posix` → 單引號、`'\''` 逸出。Windows 走既有 `startup_shell`（`workspace.rs:336`，`-NoExit -Command`）、其餘走既有 `crate::api::pane::submit` 路徑，二者與一般 `--command` 完全相同，故 profile 結束後 pane 仍停在 shell（與現行 `--command` 行為一致）。
3. `new_tab`／`WorkspaceCreate`：把 `Resolved.env` 放進 `Launch.env`（已有 `merged_env` 合併，`workspace::merged_env`）。`split`：`SplitOptions.env` → 新增在 `split_pane`（`server.rs:917`）傳給 `spawn_pane_with_shell`（現為 `&BTreeMap::new()` 的位置，E 需確認呼叫鏈 `:878-961`）。
4. GUI：`server/desktop.rs:1690/1715` 的 NewPane／NewTab 若 `profile` 為 Some → 呼叫 `profile::resolve`，錯誤映射 `GridError::InvalidRequest`（名稱不存在）／`SpawnFailed`；`profile` 為 None 則行為與現在**逐字節相同**（迴歸測試）。`desktop_backend.rs:904-914` 把 `GuiAction::NewPaneWith/NewTabWith{profile}` 帶入（D 負責此二 arm；E 只負責 server 端與 protocol）。
5. 持久化：`Pane` 新增 `pub profile: Option<String>`（`server/model.rs:63`）；`persist/mod.rs:497` 的 leaf 存 `profile` 名稱（**不存 env 值**），還原時用名稱重新解析 env；名稱已不存在 → 退為一般 shell 並在 pane 標題註記。`restored_shell` 語意不變。

### 4.4 `ProfileList` 與 pane 標頭顯示
- `Request::ProfileList` → `Reply::Json({"profiles":[{"name","description","command"}]})`，E 在 `api/mod.rs` 的 dispatch 加一臂（主控整合 mod.rs，E 提供 `profile::summaries(&State)`）。
- 標頭：`metadata/display.rs` 的 `values` 表（`:327-335`，欄位 `agent/workspace/tab/state/…`）新增 `("profile", pane.profile.as_deref().unwrap_or(""))`，使 `$profile` 可用於 `pane_template`／`sidebar_pane_template`；另外 `pane_title`（`:227-244`）的結果在 `pane.profile` 為 Some 時於**呼叫端**組成 `"{title} · {profile}"`（回傳型別是 `&str`，故改在 `:300` 附近組 `String`，勿動 `pane_title` 簽章）。GUI 標頭（`desktop_acme/terminal.rs`）讀的是 frame 內已含 title 的欄位，因此不需改 UI；若實作時發現 GridFrame 標題另有路徑（**假設**），E 回報後由主控決定是否加欄位。
- 測試：同一 CLI 兩個 profile 的兩個 pane，標題各含不同 profile 名；`profile=None` 的 pane 標題與現行完全相同。

### 4.5 帳號隔離研究（已驗證／假設）
| 項目 | 狀態 | 證據 |
|---|---|---|
| Codex 以 `CODEX_HOME` 隔離設定／登入／sessions | **已驗證（文獻＋本機）／未實跑第二帳號** | repo 內 `docs/team/codex-round10/profile-research.md:41` 記 `$CODEX_HOME/sessions`（預設 `~/.codex`）；本機 `~/.codex/` 有 `auth.json`、`sessions/`、`config.toml`（已列目錄）；`config.toml` 內亦見 `CODEX_HOME` 字樣（line 31）。**假設**：換 `CODEX_HOME` 後 `codex login` 會在新目錄產生獨立 `auth.json`（官方慣例，未在本機實跑） |
| `agy`（Google Antigravity CLI）已安裝 | **已驗證** | `C:\Users\eda\AppData\Local\agy\bin\agy.exe`，版本 `1.5.3`（`agy --version`） |
| `agy --help` 有無設定目錄旗標 | **已驗證：無** | 旗標清單只有 `--settings`（僅本次 session 的 settings.json 鍵）、`--project`、`--log-file`、`--model` 等；無 `--home`／`--config-dir`；子命令含 `install`（設定 PATH／shell） |
| agy 資料位置 | **已驗證（目錄存在）** | 使用者資料在 `%USERPROFILE%\.gemini\antigravity-cli\`（`conversations/`、`brain/`、`cli.log`…）；`%USERPROFILE%\.agy\`（`skills/`、`eda-toolkit`）；`%USERPROFILE%\.gemini\oauth_creds.json`、`google_accounts.json`（疑與 Gemini CLI 共用登入）；執行檔 `%LOCALAPPDATA%\agy\bin` |
| agy 可能的覆寫變數 | **假設（僅見字串）** | 對 `agy.exe` 以 `grep -a` 只找到字串 `ANTIGRAVITY_APP_DATA_DIR`、`ANTIGRAVITY_EXECUTABLE_DATA_DIR`、`AGY_ACCOUNT`、`AGY_ADC_AUTH`（各出現 2–9 次）；**語意、是否被讀取皆未驗證**。E 須用暫存目錄實驗：設 `ANTIGRAVITY_APP_DATA_DIR=<tmp>` 執行 `agy --version`／`agy models`（不跑推論）看是否在 `<tmp>` 建檔；結果寫入報告，無法證實則 `NOT_RUN`／`BLOCKED`，**不得在文件宣稱 agy 已支援多帳號** |
| Windows 上改 `USERPROFILE`/`HOME` 隔離 agy | **不可行（已驗證）** | CrewDesk 強制 OS `USERPROFILE`（`server.rs:531-536`、`brand.rs:119-133`）。退路：不同 Windows 使用者另開 hub；或在 Armbian／WSL hub 以 `HOME=/path` 隔離（Linux 路徑**假設**有效） |
結論：驗收用「兩個 codex profile（`CODEX_HOME` 不同）」；agy 為盡力而為的實驗項，不阻擋發版。

## 5. 共用契約提交清單與檔案所有權

### 5.1 主控先 commit（Wave 0，**可編譯、全測試綠**後才分派）
1. `Cargo.toml`：新依賴（§2.1）、`default-run`、兩個 `[[bin]]`（§1.1）；`src/cli_alias.rs`；`Cargo.lock`。
2. `src/net/{mod,paths,proto,duplex}.rs`（真實實作＋測試）；`net/{server,tls,devices,pairing,limits,cli,client}` 以最小 stub（`pub fn start(..)->Option<ServerHandle>{None}`、`pub fn run(..)->Result<i32>{bail!("not implemented")}`）佔位，`lib.rs` 加 `pub mod net; pub mod profile;`，並分派 `"lan"`、`"profile"`。
3. `src/profile.rs`：型別與 `validate`/`resolve` 簽章（stub）。
4. `desktop_model.rs`：`HubId/HubInfo/GuiState.hubs,active_hub/GuiAction::{SwitchHub,NewPaneWith,NewTabWith,RefreshHubs}`；所有 `match GuiAction` 補臂（暫 `unreachable`→改為 no-op＋TODO 由 D 補）。
5. `api::Request::ProfileList`＋`profile: Option<String>` 欄位（§4.3-1），含所有建構點機械更新。
6. `remote/store.rs` 的 `MachineKind`／`LanEndpoint` 型別與 serde 相容測試（D 之後填 `validate` 與 CRUD）。
全部 commit 後，以 `cargo +1.96.1 fmt --all --check`、`clippy --locked --workspace --all-targets -- -D warnings`、隔離環境全測試驗證（AGENTS.md）。

### 5.2 一檔一 owner
| 實作者 | 擁有（獨占寫入） | 只讀依賴 |
|---|---|---|
| **C** hub server | `src/net/server/**`（`mod.rs` 監聽/輪詢/橋接）、`net/tls.rs`、`net/devices.rs`、`net/pairing.rs`、`net/limits.rs`、`net/cli.rs`；`tests/lan_server.rs`；`docs/team/r11-hub-titlebar/report-C.md` | `net/{paths,proto,duplex}.rs`、`ipc.rs`、`brand.rs` |
| **D** client／目錄／桌面多連線 | `src/net/client/**`（`mod.rs`、`verifier.rs`、`relay.rs`、`store.rs`、`pair.rs`）、`src/remote/store.rs`、`src/remote/transport.rs`、`src/remote.rs`、`src/remote/dashboard.rs`、`src/desktop_backend.rs`、`src/desktop_hubs.rs`、`src/client.rs`（僅新增 `connect_to`）；`tests/lan_client.rs` | `net/{paths,proto,duplex}.rs`、`desktop_model.rs`（契約） |
| **E** profiles | `src/profile.rs`、`src/profile/**`、`src/config.rs`（僅 profiles 欄位與驗證呼叫）、`src/workspace.rs`、`src/api/pane/layout.rs`、`src/api/cli/**`（`--profile` 旗標與 usage）、`src/server/desktop.rs`（僅 NewPane/NewTab 兩臂）、`src/desktop_protocol.rs`（僅 GridAction 兩欄位與測試）、`src/server/model.rs`（Pane.profile）、`src/persist/mod.rs`、`src/metadata/display.rs`；`tests/profiles.rs` | `server.rs` 之 `SplitOptions`/`spawn_pane_with_shell`（若需改 `server.rs`，只動 `SplitOptions.env` 傳遞那幾行，**事先在報告 Handoff Notes 申請，由主控套 patch**） |
| **F** 改名／封裝／文件 | `src/brand.rs`（僅 `cli_executable` 與其測試）、`src/legacy_guard.rs`、`src/i18n/catalog/cli.rs`、`src/doctor.rs`、`src/bridge.rs`、`src/automation/**`、`src/collab/**`、`src/integrations.rs`、`src/inbox/**`、`src/plugins/**`、`src/metadata.rs`（僅字串）、`src/worktree.rs`、`tests/**`（僅 `CARGO_BIN_EXE_*` 取代，**tests/lan_*.rs、tests/profiles.rs 除外**）、`scripts/package_crewdesk.ps1`、`scripts/swap-release-*.ps1`（新檔）、`README*.md`、`docs/*.md`、`skills/**`、`installer/**` | — |
F 與 E 在 `src/workspace.rs`／`src/metadata.rs`／`src/api/cli/**`／`src/collab/**` 有**字串層重疊**：規則——**F 先行**（Wave 1 內 F 最先完成純字串取代並由主控立即合併），E 在其上改；E 擁有的檔案內的 `crewdesk-cli` 字串由 E 順手改，F 不碰。`lib.rs`、`api/mod.rs`、`server.rs`、`src/desktop_acme/**`、`Cargo.toml`、`CHANGELOG.md`、`agents/**`：**主控整合**。

### 5.3 主控收尾整合項
`Cargo.toml/.lock`、`lib.rs`（mod 宣告、`lan`/`profile` 分派、`desktop_run` 改用 `HubSet`）、`server.rs`（`net::server::start` 一行、`SplitOptions.env` 傳遞）、`api/mod.rs`（`ProfileList` 分派）、`CHANGELOG.md`（0.7.0：新增 LAN／profile、別名、降級注意）、`agents/supervisor/AGENTS.md` 指令改名（需主人同意）、版本號 0.7.0、`docs/team/r11-hub-titlebar/` 彙整。

## 6. 測試

### 6.1 各部分必加
- **主控 duplex／proto**：`read_limited` 超限拒絕；`fingerprint` 固定向量；duplex loopback 1 MiB 雙向、shutdown 喚醒對端、握手後 idle 時兩執行緒皆阻塞（無忙迴圈：以呼叫計數或 CPU 時間斷言 <1% 於 1 s）。
- **C**（單元＋`tests/lan_server.rs`）：自簽憑證產生並重載同指紋；配對碼 6 位數、前導零、取樣分布（拒絕取樣邊界）；TTL 過期拒絕；`attempts_left` 每次嘗試遞減、歸零後刪檔且正確碼也被拒；proof 用 `ConstantTimeEq`（原始碼 grep 無 `==` 比對 secret 的 lint 式測試可略，改以 code review 要求）；token 僅存 hash（讀 `devices.json` 斷言不含明文）；revoke 後既有連線 ≤3 s 內被斷；`disable` 斷開所有連線；allow_cidrs 擋非私網來源（用 `127.0.0.1` 設限為 `10.0.0.0/8` 驗證被關閉）；未認證洪水（17 連線）第 17 條被拒；hello 超 4 KiB／5 s 無資料被斷；IP 失敗 5 次後封鎖；**log 斷言**：觸發全部情境後讀 server log，不含任何已發出 token、配對碼、proof；ALPN 不符被拒；`lan.toml` 缺失時不綁任何 port（嘗試連線被拒）。
- **D**（單元＋`tests/lan_client.rs`）：`Machine`/`Catalog` 新舊檔相容（舊 JSON 無 `kind` 可讀；無 lan 時寫回 version 1；有 lan 時 version 2；`deny_unknown_fields` 未誤傷）；lan 機器 `validate`（壞 host／port 0／壞 hub_id）；verifier：pin 相符通過、不符硬失敗且不改檔、簽章錯誤失敗；配對互動：非互動無 `--fingerprint` 失敗；`--code -` 讀 stdin；`transport::remote` 對 SSH 機器行為不變（既有測試全綠）；`net::client::remote` 逾時／`cancel()`；relay：本機連線 → 兩個 relay 連線互不干擾、hub 離線時本機連線被關閉；`HubSet`：poll 全部、切換後 `active_hub` 正確、SwitchHub 未知 id 回錯、單一 hub 斷線不影響他者；`client.json` 權限（Unix 0600）。
- **E**（單元＋`tests/profiles.rs`）：schema 驗證（名稱、env 鍵、`USERPROFILE`/`CREWDESK_*` 被拒、cwd 相對路徑被拒、args 上限）；`config.toml` 與 `profiles.toml` 重名報錯；`profile add/list/remove` 與 `Config` 來源不可刪；`list`/`ProfileList` 絕不含 env 值（以 sentinel 值斷言）；`--profile` 與 `--command` 互斥；env 優先序；`command_line` 在 PowerShell／Posix 對含空白、單引號、`$()` 的 arg 正確引用（沿用 `transport.rs` quote 測試風格）；`tab create --profile`、`pane split --profile`、`workspace create --profile` 產生的 pane 內 `echo %VAR%`/`echo $VAR` 可見 profile env（隔離 daemon，結束時關閉）；`GridAction::NewPane{profile:None}` 序列化與舊格式逐字節相同（`skip_serializing_if`）；舊 JSON（無 profile 欄）可反序列化；persist 還原以名稱重解析、名稱消失則退為 shell；標題含 `· profile`、無 profile 者不變。
- **F**：§1.3。

### 6.2 驗收測試（主控跑，`tests/lan_loopback.rs`，同時作為手動腳本 `scripts/lan_loopback_smoke.py` 的規格）
隔離：兩個 hub，各自 `CREWDESK_HOME=<tmpA|tmpB>`、`CREWDESK_SOCKET=crewdesk-lanA-<pid>.sock` / `crewdesk-lanB-<pid>.sock`（符合 `ipc.rs:45-58`），埠 `127.0.0.1:0` 改由測試先綁空閒埠再釋放後傳入（或 `lan enable --listen 127.0.0.1:PORT`）；測試結束必須 `server stop` 兩個 daemon 並刪暫存目錄。
1. A、B 各 `lan enable --listen 127.0.0.1:<pa|pb>`；`lan status` 皆 enabled 且指紋不同。
2. 從「client 環境 C」（第三個 `CREWDESK_HOME`）：`machine add lan://127.0.0.1:<pa> --label A --code <A 的碼> --fingerprint <A 的指紋>`；同法加 B。`machine list --json` 見兩台 kind=lan。
3. 錯誤路徑：用錯碼配對 → 非 0 且訊息為 `PairingFailed`；5 次後正確碼也失敗；錯誤指紋 → 失敗；過期（測試用注入時鐘或把 `pairing.json` 的 `expires_unix` 改為過去）→ 失敗。
4. `--machine A workspace create w --cwd <tmp>`、`--machine A pane list` 得 JSON；`--machine A pane run <pane> "echo HELLO_A"` → `--machine A pane read <pane> --source recent` 含 `HELLO_A`；對 B 同樣用 `HELLO_B`；A 的輸出**不**含 `HELLO_B`（兩 hub 隔離）。
5. `federation`／`machine status` 同時列出 A、B 可用。
6. 在 A：`lan devices` 見 client 裝置 → `lan revoke <id>` → 3 s 內：既有 `--machine A …` 長連線被斷；新的 `--machine A pane list` 回 `Unauthorized`；B 不受影響。
7. profile 組合：A 上 `profile add cx1 --command <echo 程式> --env CODEX_HOME=<dirA1>`、`profile add cx2 … <dirA2>`（驗收用跨平台的 `cmd /c echo %CODEX_HOME%`／`sh -c 'echo $CODEX_HOME'` 取代真 codex）→ `--machine A tab create --profile cx1`、`… cx2` → 兩 pane 輸出不同 `CODEX_HOME`；`--machine A profile list` 不含 env 值；pane 標題含 `cx1`／`cx2`。
8. 本機回歸：不啟用 LAN 時 `lan.toml` 不存在、無任何 TCP 監聽（`netstat`/嘗試連線）。
9. 真實雙兩帳號 codex 實測（主控手動，需主人帳號）：標 `NOT_RUN` 直到執行；測試機 `armbian.lan 192.168.80.207`：在其上 `crewdesk-hub lan enable --listen 192.168.80.207:7420`，Windows 端 `machine add lan://armbian.lan:7420 …`，重做步驟 4、6（**NOT_RUN 直到實機執行**，不得以 loopback 結果代替）。

### 6.3 跨平台／aarch64-unknown-linux-gnu（Armbian）
- 本機目前只裝 `x86_64-pc-windows-msvc` target（`rustup target list --installed` 已查）；aarch64 建置**尚未驗證**。
- 程式面：`net/**` 僅用 `std::net`、`rustls`、`rcgen`、`interprocess`（Linux 用 abstract unix socket，`ipc.rs:55-61`）；不得出現 `windows-sys`、`#[cfg(windows)]` 以外的 Win API。`libc` 僅 `cfg(unix)`（已有）。檔權限 `0o600` 以 `#[cfg(unix)] std::os::unix::fs::OpenOptionsExt` 實作，Windows 無操作。
- 建置：aarch64 一律 `--no-default-features`（去掉 `desktop`／AcmeUI／wgpu，同 CI「Linux portable core」；`ci.yml:34`）。**首選**在 Armbian 本機原生建置（`rustup toolchain install 1.96.1`＋`build-essential`，ring 只需 gcc）；交叉建置備案：`gcc-aarch64-linux-gnu`＋`CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc`＋`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc`＋`rustup target add aarch64-unknown-linux-gnu`，驗證指令 `cargo +1.96.1 build --release --locked --no-default-features --target aarch64-unknown-linux-gnu`（exit code 須記錄）。
- 若 ring 在 Armbian 建置失敗，退路順序：(1) 查缺 `cc`；(2) 降 `ring` 至 0.17.14 已鎖版本以外**不**自行升級；(3) 回報主控改用 `aws-lc-rs`（需 cmake）或以 OpenSSH tunnel 取代 TLS（`machine add` 已有 SSH 路徑），不擅自換 TLS 庫。
- CI（建議，非本輪必做）：新增 `cargo check --locked --no-default-features --target aarch64-unknown-linux-gnu` 的 job（需 gcc-aarch64 套件）；先由主控在 Armbian 實機驗證後再決定加入。
- Windows MSVC：`cargo +1.96.1 build --locked` 預期不需額外工具鏈（ring 用 MSVC `cl`；**假設**，Wave 0 的 Cargo.lock 提交即為驗證點，失敗則回報 BLOCKED）。

## 7. 風險與開放項（交主控／主人）
1. 配對授權＝完整遠端執行權（D8）。若主人要「唯讀裝置」，需在代理加 frame 過濾，另開一輪。
2. TOFU 的人為比對步驟若被略過，首連可被 MITM；已用 `--fingerprint` 與非互動強制緩解。
3. Windows `key.pem`/`client.json` 依賴 `%APPDATA%` ACL，未做 DPAPI；已記為後續。
4. `Machine`/`Catalog` v2 使降級不相容（已記入 CHANGELOG）。
5. GUI v1 一次一個作用中 hub、LAN hub 無 recent session 索引。
6. agy 多帳號隔離**未證實**（§4.5）；不得對外宣稱。
7. aarch64、MSVC 無額外工具鏈建置皆**未實跑**（§6.3），Wave 0 驗證前不得宣稱。

## 變更歷史
| 版本 | 日期 | 內容 | 影響範圍 |
|------|------|------|----------|
| v1.0 | 2026-11-09 | 初版 hub／LAN／profile 規格 | docs/team/r11-hub-titlebar |

```text
Agent Role: solution_architect (design-spec author)
Instruction File: AGENTS.md (project root); role = team solution_architect
Assigned Task: write docs/team/r11-hub-titlebar/spec-hub.md (rename, LAN transport, client/GUI multi-conn, profiles, contracts, tests)
Files Modified: D:\CrewDesk\docs\team\r11-hub-titlebar\spec-hub.md (new, only this file)
Tests Executed: none (spec only). Read-only probes: grep of crewdesk-cli refs; agy --help/--version; crates.io API for rustls/rcgen/ring/hmac/getrandom versions; rustup target list
Verification Results: version/feature facts PASS (crates.io API); file:line citations read from base 5fb168f; aarch64 and MSVC builds NOT_RUN; agy account isolation NOT_RUN/unverified; second-account codex NOT_RUN
Unresolved Issues: see section 7; item 7.6 and 7.7 are open; hmac 0.12.1 and subtle versions assumed compatible with sha2 0.10.9 (not compiled)
Handoff Notes: lead commits section 5.1 contracts first (incl. duplex.rs real impl); F string-rename lands before E; chrome.rs strings belong to B; server.rs one-line hook and SplitOptions.env are lead patches
```
