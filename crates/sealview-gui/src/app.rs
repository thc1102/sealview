use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Layout, RichText, Sense, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use rfd::FileDialog;
use sealview_core::container::{
    inspect_file, seal_file, ContainerInfo, ContainerSession, SealOptions, SealReport,
};
use sealview_core::keys::{
    format_fingerprint, generate_identity, unlock_identity, write_identity_file,
    write_public_key_file, IdentityFile, Recipient, UnlockedIdentity,
};
use sealview_core::{Manifest, DEFAULT_CHUNK_SIZE};
use zeroize::{Zeroize, Zeroizing};

use crate::document::{
    classify, human_size, max_view_bytes, DocumentKind, LoadedDocument, PdfEngine,
};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, AMBER, AMBER_SOFT, BG, CARD_ALT, FAINT, GREEN, GREEN_SOFT, INPUT,
    MUTED, RED, RED_SOFT, SIDEBAR, SOFT_TEXT, TEAL, TEAL_SOFT, TEXT,
};

const IDLE_LOCK_SECONDS: u64 = 10 * 60;
const TOAST_SECONDS: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    View,
    Seal,
    Keys,
    Security,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Self::View => "查看加密文档",
            Self::Seal => "加密打包",
            Self::Keys => "身份与密钥",
            Self::Security => "安全边界",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::View => "文件只在运行时解密，明文不写入临时文件或缓存",
            Self::Seal => "只需要收件人公钥；打包端本身也没有解密能力",
            Self::Keys => "私钥经口令加密保存，解锁后才进入内存",
            Self::Security => "SealView 保护什么，以及它明确不承诺什么",
        }
    }
}

#[derive(Clone, Copy)]
enum ToastKind {
    Success,
    Error,
    Info,
}

struct Toast {
    text: String,
    kind: ToastKind,
    at: Instant,
}

struct TimerState {
    needs_periodic: bool,
    last_activity: Instant,
    idle_seconds: u64,
    toast_until: Option<Instant>,
}

struct AppPaths {
    config_dir: PathBuf,
    identity_path: PathBuf,
}

impl AppPaths {
    fn discover() -> Self {
        let config_dir = ProjectDirs::from("io", "sealview", "SealView")
            .map(|dirs| dirs.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".sealview"));
        let identity_path = config_dir.join("identity.svwkey");
        Self {
            config_dir,
            identity_path,
        }
    }
}

struct IdentityState {
    path: PathBuf,
    path_exists: bool,
    file: Option<IdentityFile>,
    public: Option<Recipient>,
    unlocked: Option<UnlockedIdentity>,
    load_error: Option<String>,
    error: Option<String>,
    passphrase: String,
    form_label: String,
    form_pass: String,
    form_confirm: String,
    pending_replace: Option<IdentityFile>,
}

impl IdentityState {
    fn load(path: PathBuf) -> Self {
        let path_exists = path.exists();
        let mut file = None;
        let mut public = None;
        let mut load_error = None;
        if path_exists {
            match fs::read(&path) {
                Ok(bytes) => match IdentityFile::parse(&bytes) {
                    Ok(parsed) => match parsed.public_identity().recipient() {
                        Ok(recipient) => {
                            public = Some(recipient);
                            file = Some(parsed);
                        }
                        Err(error) => load_error = Some(error.to_string()),
                    },
                    Err(error) => load_error = Some(error.to_string()),
                },
                Err(error) => load_error = Some(format!("无法读取身份文件：{error}")),
            }
        }
        Self {
            path,
            path_exists,
            file,
            public,
            unlocked: None,
            load_error,
            error: None,
            passphrase: String::new(),
            form_label: "我的查看端".to_string(),
            form_pass: String::new(),
            form_confirm: String::new(),
            pending_replace: None,
        }
    }
}

struct PageTexture {
    texture: TextureHandle,
    page: usize,
    width: i32,
}

struct ViewSession {
    manifest: Manifest,
    document: LoadedDocument,
}

struct ViewerState {
    path_text: String,
    info: Option<ContainerInfo>,
    inspect_error: Option<String>,
    session: Option<ViewSession>,
    error: Option<String>,
    page: usize,
    jump_page: String,
    jump_error: Option<String>,
    zoom: f32,
    pdf_texture: Option<PageTexture>,
    pdf_render_failed: Option<(usize, i32)>,
    image_texture: Option<TextureHandle>,
}

impl ViewerState {
    fn new() -> Self {
        Self {
            path_text: String::new(),
            info: None,
            inspect_error: None,
            session: None,
            error: None,
            page: 0,
            jump_page: "1".to_string(),
            jump_error: None,
            zoom: 1.0,
            pdf_texture: None,
            pdf_render_failed: None,
            image_texture: None,
        }
    }

    fn close_document(&mut self) {
        self.session = None;
        self.pdf_texture = None;
        self.pdf_render_failed = None;
        self.image_texture = None;
        self.page = 0;
        self.jump_page = "1".to_string();
        self.jump_error = None;
        self.zoom = 1.0;
        self.error = None;
    }

    fn clear_all(&mut self) {
        self.close_document();
        self.path_text.clear();
        self.info = None;
        self.inspect_error = None;
    }
}

struct RecipientEntry {
    recipient: Recipient,
    path: Option<PathBuf>,
}

enum SealEvent {
    Progress { done: u64, total: u64 },
    Done(Result<SealReport, String>),
}

struct SealJob {
    rx: Receiver<SealEvent>,
    done: u64,
    total: u64,
}

struct SealerState {
    input_text: String,
    output_text: String,
    output_auto: bool,
    input_size: Option<u64>,
    recipients: Vec<RecipientEntry>,
    recipient_path: String,
    overwrite: bool,
    job: Option<SealJob>,
    error: Option<String>,
    report: Option<SealReport>,
}

impl SealerState {
    fn new() -> Self {
        Self {
            input_text: String::new(),
            output_text: String::new(),
            output_auto: true,
            input_size: None,
            recipients: Vec::new(),
            recipient_path: String::new(),
            overwrite: false,
            job: None,
            error: None,
            report: None,
        }
    }
}

pub struct SealViewApp {
    paths: AppPaths,
    tab: Tab,
    identity: IdentityState,
    viewer: ViewerState,
    sealer: SealerState,
    pdf_engine: Option<PdfEngine>,
    pdf_error: Option<String>,
    toast: Option<Toast>,
    last_activity: Instant,
    idle_lock_seconds: u64,
    timer_state: Arc<Mutex<TimerState>>,
}

impl SealViewApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::configure(&cc.egui_ctx);
        let paths = AppPaths::discover();
        let identity = IdentityState::load(paths.identity_path.clone());
        let tab = if identity.file.is_none() {
            Tab::Keys
        } else {
            Tab::View
        };
        let (pdf_engine, pdf_error) = match PdfEngine::load() {
            Ok(engine) => (Some(engine), None),
            Err(error) => (None, Some(error)),
        };
        // QA hook: shorten the idle timer for automated lock testing.
        let idle_lock_seconds = std::env::var("SEALVIEW_IDLE_LOCK_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value >= 5)
            .unwrap_or(IDLE_LOCK_SECONDS);
        // Wake the UI only when a real deadline (toast dismissal or idle
        // auto-lock) is due, instead of repainting continuously while idle.
        let timer_state = Arc::new(Mutex::new(TimerState {
            needs_periodic: false,
            last_activity: Instant::now(),
            idle_seconds: idle_lock_seconds,
            toast_until: None,
        }));
        let timer_ctx = cc.egui_ctx.clone();
        let timer_shared = timer_state.clone();
        let _ = thread::Builder::new()
            .name("sealview-timer".to_string())
            .spawn(move || loop {
                thread::sleep(Duration::from_millis(250));
                let request = match timer_shared.lock() {
                    Ok(state) => {
                        let now = Instant::now();
                        let idle_due = state.needs_periodic
                            && now.saturating_duration_since(state.last_activity)
                                >= Duration::from_secs(state.idle_seconds);
                        let toast_due = state.toast_until.is_some_and(|until| now >= until);
                        idle_due || toast_due
                    }
                    Err(_) => break,
                };
                if request {
                    timer_ctx.request_repaint();
                }
            });
        Self {
            paths,
            tab,
            identity,
            viewer: ViewerState::new(),
            sealer: SealerState::new(),
            pdf_engine,
            pdf_error,
            toast: None,
            last_activity: Instant::now(),
            idle_lock_seconds,
            timer_state,
        }
    }

    fn notify(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
    }

    fn lock_identity(&mut self, reason: &str) {
        let had_secret = self.identity.unlocked.is_some() || self.viewer.session.is_some();
        self.identity.unlocked = None;
        self.identity.error = None;
        clear_secret(&mut self.identity.passphrase);
        clear_secret(&mut self.identity.form_pass);
        clear_secret(&mut self.identity.form_confirm);
        self.viewer.clear_all();
        self.last_activity = Instant::now();
        if had_secret {
            self.notify(reason, ToastKind::Info);
        }
    }

    fn attempt_unlock(&mut self) -> bool {
        if self.identity.unlocked.is_some() {
            return true;
        }
        let Some(file) = self.identity.file.as_ref() else {
            self.identity.error =
                Some("尚未配置查看端身份。请先在“身份与密钥”中生成或导入 .svwkey。".to_string());
            return false;
        };
        if self.identity.passphrase.is_empty() {
            self.identity.error = Some("请输入身份口令。".to_string());
            return false;
        }
        let result = unlock_identity(file, &self.identity.passphrase);
        match result {
            Ok(unlocked) => {
                self.identity.unlocked = Some(unlocked);
                self.identity.error = None;
                clear_secret(&mut self.identity.passphrase);
                true
            }
            Err(error) => {
                self.identity.error = Some(error.to_string());
                false
            }
        }
    }

    fn generate_identity_ui(&mut self) {
        self.identity.error = None;
        if self.identity.path_exists {
            self.identity.error =
                Some("身份文件已存在。为避免覆盖唯一私钥，请先备份并移除旧文件。".to_string());
            return;
        }
        let label = self.identity.form_label.trim().to_string();
        if label.is_empty() {
            self.identity.error = Some("请输入身份名称。".to_string());
            return;
        }
        let pass = Zeroizing::new(self.identity.form_pass.clone());
        if pass.as_str().chars().count() < 8 {
            self.identity.error = Some("新口令至少需要 8 个字符。".to_string());
            return;
        }
        if pass.as_str() != self.identity.form_confirm {
            self.identity.error = Some("两次输入的口令不一致。".to_string());
            return;
        }
        let generated = generate_identity(&label, pass.as_str());
        let (file, public) = match generated {
            Ok(value) => value,
            Err(error) => {
                self.identity.error = Some(error.to_string());
                return;
            }
        };
        if let Some(parent) = self.identity.path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                self.identity.error = Some(format!("无法创建配置目录：{error}"));
                return;
            }
        }
        if let Err(error) = write_identity_file(&self.identity.path, &file) {
            self.identity.error = Some(format!("无法写入身份文件：{error}"));
            return;
        }
        let public_path = self.identity.path.with_extension("svwpub");
        let public_write =
            write_public_key_file(&public_path, &public).map_err(|error| error.to_string());
        let unlocked = unlock_identity(&file, pass.as_str()).ok();
        let recipient = public.recipient().ok();
        self.identity.file = Some(file);
        self.identity.public = recipient;
        self.identity.unlocked = unlocked;
        self.identity.path_exists = true;
        self.identity.load_error = None;
        self.identity.pending_replace = None;
        clear_secret(&mut self.identity.form_pass);
        clear_secret(&mut self.identity.form_confirm);
        clear_secret(&mut self.identity.passphrase);
        match public_write {
            Ok(()) => self.notify(
                format!("身份已生成并解锁。公钥已导出到 {}", public_path.display()),
                ToastKind::Success,
            ),
            Err(error) => self.notify(
                format!("身份已生成，但自动导出公钥失败：{error}"),
                ToastKind::Info,
            ),
        }
    }

    fn pick_identity(&mut self) {
        if self.identity.unlocked.is_some() {
            self.identity.error = Some("请先锁定当前身份，再导入其他身份。".to_string());
            return;
        }
        if let Some(path) = FileDialog::new()
            .set_title("导入 SealView 身份文件")
            .add_filter("SealView 身份", &["svwkey"])
            .set_directory(&self.paths.config_dir)
            .pick_file()
        {
            self.import_identity_path(&path);
        }
    }

    fn import_identity_path(&mut self, path: &Path) {
        if self.identity.unlocked.is_some() {
            self.identity.error = Some("请先锁定当前身份，再导入其他身份。".to_string());
            return;
        }
        let parsed = fs::read(path)
            .map_err(|error| format!("无法读取身份文件：{error}"))
            .and_then(|bytes| IdentityFile::parse(&bytes).map_err(|error| error.to_string()));
        match parsed {
            Ok(file) => {
                if self.identity.file.is_some() {
                    self.identity.pending_replace = Some(file);
                    self.identity.error = None;
                } else {
                    self.install_identity(file);
                }
            }
            Err(error) => self.identity.error = Some(error),
        }
    }

    fn install_identity(&mut self, file: IdentityFile) {
        let public = match file.public_identity().recipient() {
            Ok(public) => public,
            Err(error) => {
                self.identity.error = Some(error.to_string());
                return;
            }
        };
        if let Some(parent) = self.identity.path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                self.identity.error = Some(format!("无法创建配置目录：{error}"));
                return;
            }
        }
        if let Err(error) = write_identity_file(&self.identity.path, &file) {
            self.identity.error = Some(format!("无法写入身份文件：{error}"));
            return;
        }
        let public_path = self.identity.path.with_extension("svwpub");
        let _ = write_public_key_file(&public_path, &public.public_identity());
        let had_session = self.viewer.session.is_some();
        self.identity.file = Some(file);
        self.identity.public = Some(public);
        self.identity.path_exists = true;
        self.identity.unlocked = None;
        self.identity.pending_replace = None;
        self.identity.load_error = None;
        self.identity.error = None;
        clear_secret(&mut self.identity.passphrase);
        self.viewer.clear_all();
        if had_session {
            self.notify(
                "身份已更换，原文档会话已清除。输入新口令解锁。",
                ToastKind::Info,
            );
        } else {
            self.notify("身份已导入。输入口令后即可解锁。", ToastKind::Success);
        }
    }

    fn export_public_key(&mut self) {
        let Some(public) = self.identity.public.as_ref() else {
            self.identity.error = Some("尚未配置身份，无法导出公钥。".to_string());
            return;
        };
        let Some(mut path) = FileDialog::new()
            .set_title("导出收件人公钥")
            .add_filter("SealView 公钥", &["svwpub"])
            .set_file_name("sealview-public.svwpub")
            .set_directory(&self.paths.config_dir)
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("svwpub");
        }
        match write_public_key_file(&path, &public.public_identity()) {
            Ok(()) => self.notify(
                format!("公钥已导出到 {}", path.display()),
                ToastKind::Success,
            ),
            Err(error) => self.identity.error = Some(format!("导出失败：{error}")),
        }
    }

    fn set_view_path(&mut self, path: PathBuf) {
        self.viewer.close_document();
        self.viewer.info = None;
        self.viewer.inspect_error = None;
        self.viewer.error = None;
        self.viewer.path_text = path.display().to_string();
        self.refresh_inspect();
    }

    fn refresh_inspect(&mut self) {
        self.viewer.inspect_error = None;
        self.viewer.info = None;
        let trimmed = self.viewer.path_text.trim();
        if trimmed.is_empty() {
            return;
        }
        match inspect_file(Path::new(trimmed)) {
            Ok(info) => self.viewer.info = Some(info),
            Err(error) => {
                self.viewer.inspect_error = Some(format!("无法读取容器：{error}"));
            }
        }
    }

    fn open_selected(&mut self, ctx: &egui::Context) {
        self.viewer.error = None;
        self.identity.error = None;
        let input = self.viewer.path_text.trim().to_string();
        if input.is_empty() {
            self.viewer.error = Some("请先选择 .svw 容器。".to_string());
            return;
        }
        if !self.attempt_unlock() {
            self.viewer.error = Some("无法解锁查看端身份，请检查口令。".to_string());
            return;
        }
        let result = (|| -> Result<(ViewSession, Option<TextureHandle>), String> {
            let identity = self
                .identity
                .unlocked
                .as_ref()
                .ok_or_else(|| "身份尚未解锁。".to_string())?;
            let mut container =
                ContainerSession::open(Path::new(&input), identity).map_err(|e| e.to_string())?;
            let manifest = container.manifest.clone();
            let kind = classify(&manifest.name, &manifest.mime);
            if kind == DocumentKind::Unsupported {
                return Err(
                    "该类型不支持内嵌查看。为保证明文不落盘，SealView 不会调用系统外部查看器。"
                        .to_string(),
                );
            }
            let limit = max_view_bytes(kind);
            if manifest.size > limit {
                return Err(format!(
                    "该文档为 {}，超过此类型 {} 的内存查看上限。",
                    human_size(manifest.size),
                    human_size(limit)
                ));
            }
            let data = container
                .read_all(limit)
                .map_err(|error| error.to_string())?;
            let document = LoadedDocument::from_bytes(
                &manifest.name,
                &manifest.mime,
                &data,
                self.pdf_engine.as_ref(),
            )?;
            let texture = document.image.as_ref().map(|image| {
                ctx.load_texture(
                    "sealview-document-image",
                    image.clone(),
                    TextureOptions::LINEAR,
                )
            });
            Ok((ViewSession { manifest, document }, texture))
        })();

        match result {
            Ok((session, texture)) => {
                self.viewer.session = Some(session);
                self.viewer.image_texture = texture;
                self.viewer.page = 0;
                self.viewer.jump_page = "1".to_string();
                self.viewer.jump_error = None;
                self.viewer.zoom = 1.0;
                self.viewer.pdf_texture = None;
                self.viewer.pdf_render_failed = None;
                self.viewer.error = None;
                self.notify("文档已解密并加载，仅保存在内存中。", ToastKind::Success);
                ctx.request_repaint();
            }
            Err(error) => {
                self.viewer.error = Some(error);
            }
        }
    }

    fn ensure_pdf_texture(&mut self, ctx: &egui::Context, available_width: f32) {
        let (page, zoom, is_pdf) = match self.viewer.session.as_ref() {
            Some(session) => (
                self.viewer.page,
                self.viewer.zoom,
                session.document.kind == DocumentKind::Pdf,
            ),
            None => return,
        };
        if !is_pdf {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let desired = ((available_width * ppp * zoom).round() as i32).clamp(240, 5000);
        if let Some(rendered) = self.viewer.pdf_texture.as_ref() {
            if rendered.page == page && (rendered.width - desired).abs() <= 64 {
                return;
            }
        }
        if self.viewer.pdf_render_failed == Some((page, desired)) {
            return;
        }
        let Some(engine) = self.pdf_engine.as_ref() else {
            self.viewer.error = Some(
                self.pdf_error
                    .clone()
                    .unwrap_or_else(|| "PDFium 未加载。".to_string()),
            );
            self.viewer.pdf_render_failed = Some((page, desired));
            return;
        };
        let rendered = {
            let Some(session) = self.viewer.session.as_ref() else {
                return;
            };
            let Some(pdf) = session.document.pdf.as_ref() else {
                return;
            };
            engine.render_page(pdf, page, desired)
        };
        match rendered {
            Ok(image) => {
                let texture = ctx.load_texture("sealview-pdf-page", image, TextureOptions::LINEAR);
                self.viewer.pdf_texture = Some(PageTexture {
                    texture,
                    page,
                    width: desired,
                });
                self.viewer.pdf_render_failed = None;
                self.viewer.error = None;
            }
            Err(error) => {
                self.viewer.pdf_render_failed = Some((page, desired));
                self.viewer.error = Some(error);
            }
        }
    }

    fn set_seal_input(&mut self, path: PathBuf) {
        self.sealer.input_text = path.display().to_string();
        self.sealer.input_size = fs::metadata(&path).ok().map(|m| m.len());
        if self.sealer.output_auto {
            self.sealer.output_text = auto_output_for(&path);
        }
        self.sealer.error = None;
        self.sealer.report = None;
    }

    fn pick_seal_input(&mut self) {
        if let Some(path) = FileDialog::new().set_title("选择要加密的文件").pick_file() {
            self.set_seal_input(path);
        }
    }

    fn pick_seal_output(&mut self) {
        let mut dialog = FileDialog::new()
            .set_title("保存加密容器")
            .add_filter("SealView 容器", &["svw"])
            .set_file_name("sealed.svw");
        if let Some(parent) = Path::new(self.sealer.input_text.trim()).parent() {
            if parent.is_dir() {
                dialog = dialog.set_directory(parent);
            }
        }
        if let Some(path) = dialog.save_file() {
            let mut path = path;
            if path.extension().is_none() {
                path.set_extension("svw");
            }
            self.sealer.output_text = path.display().to_string();
            self.sealer.output_auto = false;
        }
    }

    fn pick_recipients(&mut self) {
        let paths = FileDialog::new()
            .set_title("选择收件人公钥")
            .add_filter("SealView 公钥", &["svwpub"])
            .set_directory(&self.paths.config_dir)
            .pick_files();
        let Some(paths) = paths else {
            return;
        };
        for path in paths {
            let _ = self.add_recipient_path(&path);
        }
    }

    fn add_recipient_from_text(&mut self) {
        let text = self.sealer.recipient_path.trim().to_string();
        if text.is_empty() {
            self.sealer.error = Some("请输入收件人公钥文件路径。".to_string());
            return;
        }
        match self.add_recipient_path(Path::new(&text)) {
            Ok(()) => {
                self.sealer.recipient_path.clear();
                self.sealer.error = None;
                self.notify("已添加收件人公钥。", ToastKind::Success);
            }
            Err(error) => self.sealer.error = Some(error),
        }
    }

    fn add_recipient_path(&mut self, path: &Path) -> Result<(), String> {
        let recipient = fs::read(path)
            .map_err(|error| format!("无法读取公钥：{error}"))
            .and_then(|bytes| Recipient::parse_file(&bytes).map_err(|error| error.to_string()))?;
        if self
            .sealer
            .recipients
            .iter()
            .any(|entry| entry.recipient.fingerprint == recipient.fingerprint)
        {
            return Err("这位收件人已经在列表中。".to_string());
        }
        self.sealer.recipients.push(RecipientEntry {
            recipient,
            path: Some(path.to_path_buf()),
        });
        self.sealer.error = None;
        Ok(())
    }

    fn start_sealing(&mut self, ctx: &egui::Context) {
        if self.sealer.job.is_some() {
            return;
        }
        self.sealer.error = None;
        let input = PathBuf::from(self.sealer.input_text.trim());
        let output = PathBuf::from(self.sealer.output_text.trim());
        if input.as_os_str().is_empty() {
            self.sealer.error = Some("请选择要加密的源文件。".to_string());
            return;
        }
        if output.as_os_str().is_empty() {
            self.sealer.error = Some("请设置输出 .svw 路径。".to_string());
            return;
        }
        if self.sealer.recipients.is_empty() {
            self.sealer.error = Some("至少添加一个收件人公钥。".to_string());
            return;
        }
        let size = match fs::metadata(&input) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => {
                self.sealer.error = Some("源路径不是普通文件。".to_string());
                return;
            }
            Err(error) => {
                self.sealer.error = Some(format!("无法读取源文件：{error}"));
                return;
            }
        };
        if output.exists() && !self.sealer.overwrite {
            self.sealer.error =
                Some("输出文件已存在。勾选“覆盖已存在的输出”或更换路径。".to_string());
            return;
        }
        let recipients: Vec<Recipient> = self
            .sealer
            .recipients
            .iter()
            .map(|entry| entry.recipient.clone())
            .collect();
        let options = SealOptions {
            chunk_size: DEFAULT_CHUNK_SIZE,
            overwrite: self.sealer.overwrite,
            created_at: 0,
        };
        let (tx, rx) = mpsc::channel();
        let progress_tx = tx.clone();
        let repaint_ctx = ctx.clone();
        let input_for_thread = input.clone();
        let output_for_thread = output.clone();
        let mut last_percent = 101u8;
        thread::spawn(move || {
            let result = seal_file(
                &input_for_thread,
                &output_for_thread,
                &recipients,
                &options,
                &mut |done, total| {
                    let percent = if total == 0 {
                        100
                    } else {
                        ((done.min(total) as f64 / total as f64) * 100.0) as u8
                    };
                    if percent != last_percent {
                        last_percent = percent;
                        let _ = progress_tx.send(SealEvent::Progress { done, total });
                        repaint_ctx.request_repaint();
                    }
                },
            );
            let _ = tx.send(SealEvent::Done(result.map_err(|error| error.to_string())));
            repaint_ctx.request_repaint();
        });
        self.sealer.report = None;
        self.sealer.job = Some(SealJob {
            rx,
            done: 0,
            total: size,
        });
    }

    fn poll_sealing(&mut self, ctx: &egui::Context) {
        let mut finished: Option<Result<SealReport, String>> = None;
        if let Some(job) = self.sealer.job.as_mut() {
            loop {
                match job.rx.try_recv() {
                    Ok(SealEvent::Progress { done, total }) => {
                        job.done = done;
                        job.total = total;
                    }
                    Ok(SealEvent::Done(result)) => {
                        finished = Some(result);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = Some(Err("加密线程意外终止。".to_string()));
                        break;
                    }
                }
            }
        }
        if let Some(result) = finished {
            self.sealer.job = None;
            match result {
                Ok(report) => {
                    let message = format!(
                        "已生成 {}（{}，{} 个数据块）",
                        report.output.display(),
                        human_size(report.file_size),
                        report.chunk_count
                    );
                    self.sealer.report = Some(report);
                    self.notify(message, ToastKind::Success);
                }
                Err(error) => {
                    self.sealer.error = Some(error);
                    self.notify("加密失败，请查看错误提示。", ToastKind::Error);
                }
            }
        }
        if self.sealer.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn handle_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            let Some(path) = file.path else {
                continue;
            };
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
                .unwrap_or_default();
            match extension.as_str() {
                "svw" => {
                    self.tab = Tab::View;
                    self.set_view_path(path);
                    self.notify("已选择容器，请输入口令解锁并打开。", ToastKind::Info);
                }
                "svwpub" => {
                    self.tab = Tab::Seal;
                    match self.add_recipient_path(&path) {
                        Ok(()) => self.notify("已添加收件人公钥。", ToastKind::Success),
                        Err(error) => self.notify(error, ToastKind::Error),
                    }
                }
                "svwkey" => {
                    self.tab = Tab::Keys;
                    self.import_identity_path(&path);
                }
                _ => {
                    self.notify(
                        "仅支持拖入 .svw 容器、.svwpub 公钥或 .svwkey 身份文件。",
                        ToastKind::Error,
                    );
                }
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(40.0, 40.0), Sense::hover());
            ui.painter().rect_filled(rect, 12.0, ACCENT);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "SV",
                FontId::proportional(14.0),
                Color32::WHITE,
            );
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(RichText::new("SealView").size(18.0).strong().color(TEXT));
                ui.label(RichText::new("密文文档查看器").size(11.5).color(FAINT));
            });
        });
        ui.add_space(22.0);

        let entries = [
            (Tab::View, "查看文档"),
            (Tab::Seal, "加密打包"),
            (Tab::Keys, "身份与密钥"),
            (Tab::Security, "安全边界"),
        ];
        for (tab, label) in entries {
            if sidebar_nav(ui, label, self.tab == tab) {
                self.tab = tab;
            }
        }

        let remaining = ui.available_height();
        if remaining > 270.0 {
            ui.add_space(remaining - 270.0);
        }
        theme::inner_card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_width(ui.available_width());
            theme::section_label(ui, "查看端身份");
            ui.add_space(2.0);
            match (&self.identity.public, &self.identity.unlocked) {
                (Some(public), Some(unlocked)) => {
                    ui.label(
                        RichText::new(unlocked.label.as_str())
                            .size(13.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new(short_fingerprint(&public.fingerprint))
                            .size(10.5)
                            .color(MUTED),
                    );
                    ui.horizontal(|ui| {
                        theme::pill_dot(ui, GREEN);
                        ui.label(RichText::new("已解锁").size(11.5).color(GREEN));
                    });
                }
                (Some(public), None) => {
                    ui.label(
                        RichText::new(public.label.as_str())
                            .size(13.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new(short_fingerprint(&public.fingerprint))
                            .size(10.5)
                            .color(MUTED),
                    );
                    ui.horizontal(|ui| {
                        theme::pill_dot(ui, AMBER);
                        ui.label(RichText::new("已锁定").size(11.5).color(AMBER));
                    });
                }
                _ => {
                    ui.label(RichText::new("尚未配置").size(13.0).strong().color(MUTED));
                    ui.label(RichText::new("生成或导入 .svwkey").size(11.0).color(FAINT));
                }
            }
            ui.add_space(2.0);
            if ui.add(theme::ghost_button("管理身份")).clicked() {
                self.tab = Tab::Keys;
            }
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new("X25519 · HPKE · AES-256-GCM")
                .size(10.5)
                .color(FAINT),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "v{} · 离线 · 无网络请求",
                env!("CARGO_PKG_VERSION")
            ))
            .size(11.0)
            .color(FAINT),
        );
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(self.tab.title())
                        .size(26.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(2.0);
                ui.label(RichText::new(self.tab.subtitle()).size(13.0).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.identity.unlocked.is_some()
                    && ui
                        .add(theme::secondary_button("锁定并清除"))
                        .on_hover_text("清除内存中的私钥、桌面内容和临时口令")
                        .clicked()
                {
                    self.lock_identity("已锁定，私钥与文档会话已从内存清除。");
                }
                if self.identity.unlocked.is_some() {
                    theme::chip(ui, "密钥已解锁", GREEN, GREEN_SOFT);
                } else if self.identity.file.is_some() {
                    theme::chip(ui, "密钥已锁定", AMBER, AMBER_SOFT);
                } else {
                    theme::chip(ui, "未配置身份", FAINT, CARD_ALT);
                }
                theme::chip(ui, "仅内存查看", TEAL, TEAL_SOFT);
            });
        });
    }

    fn central(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.top_bar(ui);
        ui.add_space(18.0);
        if self.tab == Tab::View && self.viewer.session.is_some() {
            self.loaded_view(ui, ctx);
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt(("sealview-tab-scroll", self.tab as u8))
                .show(ui, |ui| match self.tab {
                    Tab::View => self.view_tab(ui, ctx),
                    Tab::Seal => self.seal_tab(ui, ctx),
                    Tab::Keys => self.keys_tab(ui),
                    Tab::Security => self.security_tab(ui),
                });
        }
    }

    fn toast_overlay(&self, ctx: &egui::Context) {
        let Some(toast) = self.toast.as_ref() else {
            return;
        };
        let (fg, bg) = match toast.kind {
            ToastKind::Success => (GREEN, Color32::from_rgb(10, 38, 31)),
            ToastKind::Error => (RED, Color32::from_rgb(41, 17, 22)),
            ToastKind::Info => (
                Color32::from_rgb(147, 197, 253),
                Color32::from_rgb(16, 31, 57),
            ),
        };
        egui::Area::new(egui::Id::new("sealview-toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-24.0, -22.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(bg)
                    .corner_radius(12.0)
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .stroke(egui::Stroke::new(1.0_f32, fg.gamma_multiply(0.35)))
                    .show(ui, |ui| {
                        ui.set_max_width(460.0);
                        ui.horizontal(|ui| {
                            theme::pill_dot(ui, fg);
                            ui.label(RichText::new(toast.text.as_str()).size(13.0).color(TEXT));
                        });
                    });
            });
    }

    fn keys_tab(&mut self, ui: &mut Ui) {
        if let Some(error) = self.identity.load_error.clone() {
            notice(ui, &error, RED, RED_SOFT);
            ui.add_space(10.0);
        }

        if self.identity.file.is_none() {
            if self.identity.path_exists {
                theme::card().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("现有身份文件无法读取")
                            .size(18.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(self.identity.path.display().to_string())
                            .size(12.0)
                            .color(MUTED),
                    );
                    ui.add_space(10.0);
                    notice(
                        ui,
                        self.identity
                            .load_error
                            .as_deref()
                            .unwrap_or("身份文件无效。"),
                        RED,
                        RED_SOFT,
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "为避免误覆盖，SealView 不会自动重建。请先备份/移走该文件，或导入一个有效的 .svwkey 替换它。",
                        )
                        .size(12.5)
                        .color(MUTED),
                    );
                    ui.add_space(10.0);
                    if ui.add(theme::primary_button("导入有效身份…")).clicked() {
                        self.pick_identity();
                    }
                });
                if let Some(error) = self.identity.error.clone() {
                    ui.add_space(10.0);
                    notice(ui, &error, RED, RED_SOFT);
                }
                return;
            }

            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("创建查看端身份")
                                .size(18.0)
                                .strong()
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(
                                "这一步生成一对 X25519 密钥。私钥用口令加密后保存在本机，公钥可交给打包方。",
                            )
                            .size(12.5)
                            .color(MUTED),
                        );
                    });
                });
                ui.add_space(14.0);
                theme::section_label(ui, "身份名称");
                let _ = theme::field(ui, &mut self.identity.form_label, "例如：Bob 的查看端");
                ui.add_space(4.0);
                theme::section_label(ui, "设置解锁口令（至少 8 个字符）");
                let _ = theme::password_field(ui, &mut self.identity.form_pass, "输入新口令");
                ui.add_space(4.0);
                theme::section_label(ui, "再次输入口令");
                let _ = theme::password_field(ui, &mut self.identity.form_confirm, "重复口令");
                ui.add_space(8.0);
                notice(
                    ui,
                    "口令丢失后无法恢复私钥；请离线备份 .svwkey 和口令。优先使用长口令或口令短语。",
                    AMBER,
                    AMBER_SOFT,
                );
                ui.add_space(10.0);
                if ui.add(theme::primary_button("生成身份并解锁")).clicked() {
                    self.generate_identity_ui();
                }
            });

            ui.add_space(14.0);
            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("已有身份？").size(16.0).strong().color(TEXT));
                ui.label(
                    RichText::new("导入另一台机器上生成的 .svwkey。导入会要求你再次确认。")
                        .size(12.5)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                if ui.add(theme::secondary_button("导入身份文件…")).clicked() {
                    self.pick_identity();
                }
            });
            if let Some(error) = self.identity.error.clone() {
                ui.add_space(10.0);
                notice(ui, &error, RED, RED_SOFT);
            }
            return;
        }

        let (label, fingerprint, file_path, public_path) = {
            let file = self.identity.file.as_ref().expect("identity checked above");
            let label = file.label.clone();
            let fingerprint = self
                .identity
                .public
                .as_ref()
                .map(|public| format_fingerprint(&public.fingerprint))
                .unwrap_or_default();
            let file_path = self.identity.path.display().to_string();
            let public_path = self
                .identity
                .path
                .with_extension("svwpub")
                .display()
                .to_string();
            (label, fingerprint, file_path, public_path)
        };
        let unlocked = self.identity.unlocked.is_some();

        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label.as_str())
                        .size(19.0)
                        .strong()
                        .color(TEXT),
                );
                if unlocked {
                    theme::chip(ui, "已解锁", GREEN, GREEN_SOFT);
                } else {
                    theme::chip(ui, "已锁定", AMBER, AMBER_SOFT);
                }
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(fingerprint.as_str())
                    .size(14.0)
                    .color(Color32::from_rgb(191, 207, 232))
                    .monospace(),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("身份文件：{file_path}"))
                    .size(11.5)
                    .color(FAINT),
            );
            ui.label(
                RichText::new(format!("公钥文件：{public_path}"))
                    .size(11.5)
                    .color(FAINT),
            );
            ui.add_space(10.0);
            ui.label(
                RichText::new(
                    "私钥以 Argon2id（64 MiB、3 次迭代）+ AES-256-GCM 加密保存；解锁后才进入内存。",
                )
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(12.0);
            theme::divider(ui);
            ui.add_space(6.0);
            if unlocked {
                ui.label(
                    RichText::new("密钥当前已解锁。查看文档时无需再次输入口令。")
                        .size(12.5)
                        .color(GREEN),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::secondary_button("导出公钥…")).clicked() {
                        self.export_public_key();
                    }
                    if ui.add(theme::danger_button("锁定并清除")).clicked() {
                        self.lock_identity("已锁定，私钥与文档会话已从内存清除。");
                    }
                });
            } else {
                theme::section_label(ui, "输入口令解锁");
                let response = theme::password_field(ui, &mut self.identity.passphrase, "身份口令");
                let enter =
                    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if (ui.add(theme::primary_button("解锁身份")).clicked() || enter)
                        && self.attempt_unlock()
                    {
                        self.notify("身份已解锁。", ToastKind::Success);
                    }
                    if ui.add(theme::secondary_button("导出公钥…")).clicked() {
                        self.export_public_key();
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new("导出公钥不需要口令；公钥可以安全发给任何打包方。")
                        .size(11.5)
                        .color(FAINT),
                );
            }
            ui.add_space(8.0);
            theme::divider(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let import_enabled = !unlocked;
                if ui
                    .add_enabled(import_enabled, theme::secondary_button("导入其他身份…"))
                    .clicked()
                {
                    self.pick_identity();
                }
                if !import_enabled {
                    ui.label(RichText::new("导入前请先锁定").size(11.5).color(FAINT));
                }
            });
        });

        if let Some(pending) = self.identity.pending_replace.as_ref() {
            let pending_label = pending.label.clone();
            ui.add_space(12.0);
            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("确认替换当前身份？")
                        .size(16.0)
                        .strong()
                        .color(AMBER),
                );
                ui.label(
                    RichText::new(format!(
                        "即将用“{pending_label}”替换当前身份文件。旧身份若没有备份，将无法再打开只加密给它的容器。"
                    ))
                    .size(12.5)
                    .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::danger_button("确认替换")).clicked() {
                        if let Some(file) = self.identity.pending_replace.take() {
                            self.install_identity(file);
                        }
                    }
                    if ui.add(theme::secondary_button("取消")).clicked() {
                        self.identity.pending_replace = None;
                    }
                });
            });
        }

        if let Some(error) = self.identity.error.clone() {
            ui.add_space(10.0);
            notice(ui, &error, RED, RED_SOFT);
        }
    }

    fn view_tab(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.viewer.session.is_some() {
            self.loaded_view(ui, ctx);
            return;
        }

        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("打开 .svw 容器")
                    .size(18.0)
                    .strong()
                    .color(TEXT),
            );
            ui.label(
                RichText::new(
                    "选择一个加密文件，再使用你的查看端身份解锁。也可以把文件直接拖进窗口。",
                )
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(12.0);
            theme::section_label(ui, "容器路径");
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 180.0).max(180.0);
                let response = theme::field_sized(
                    ui,
                    &mut self.viewer.path_text,
                    "选择或输入 .svw 文件路径",
                    field_width,
                );
                if response.changed() {
                    self.viewer.info = None;
                    self.viewer.inspect_error = None;
                    self.viewer.error = None;
                }
                if ui.add(theme::secondary_button("浏览…")).clicked() {
                    if let Some(path) = FileDialog::new()
                        .set_title("选择 SealView 容器")
                        .add_filter("SealView 容器", &["svw"])
                        .pick_file()
                    {
                        self.set_view_path(path);
                    }
                }
                if ui.add(theme::secondary_button("读取信息")).clicked() {
                    self.refresh_inspect();
                }
            });
            if let Some(error) = self.viewer.inspect_error.clone() {
                ui.add_space(8.0);
                notice(ui, &error, RED, RED_SOFT);
            }
        });

        if let Some(info) = self.viewer.info.as_ref() {
            let uuid = info.header.file_uuid_hex();
            let file_len = info.file_len;
            let chunk_size = info.header.chunk_size;
            let slot_count = info.header.slots.len();
            let fingerprints: Vec<String> = info
                .header
                .slots
                .iter()
                .map(|slot| format_fingerprint(&slot.fingerprint))
                .collect();
            let matching = self
                .identity
                .public
                .as_ref()
                .map(|public| {
                    info.header
                        .slots
                        .iter()
                        .any(|slot| slot.fingerprint == public.fingerprint)
                })
                .unwrap_or(false);
            ui.add_space(14.0);
            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::section_label(ui, "容器信息（无需密钥即可见）");
                    if matching {
                        theme::chip(ui, "包含你的密钥槽", TEAL, TEAL_SOFT);
                    }
                });
                ui.add_space(4.0);
                info_row(ui, "容器 ID", &uuid);
                info_row(ui, "容器大小", &format!("{}（{} 字节）", human_size(file_len), file_len));
                info_row(ui, "分块大小", &format!("{} 字节", chunk_size));
                info_row(ui, "密钥槽", &format!("{slot_count} 个"));
                for (index, fingerprint) in fingerprints.iter().enumerate() {
                    info_row(ui, &format!("收件人 {}", index + 1), fingerprint);
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "原文件名、类型、大小和内容都在加密清单/数据块内，没有私钥无法看到。文件大小会暴露大致规模。",
                    )
                    .size(11.5)
                    .color(FAINT),
                );
            });
        }

        ui.add_space(14.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            theme::section_label(ui, "查看端身份");
            if self.identity.file.is_none() {
                notice(
                    ui,
                    "尚未配置查看端身份。请先生成或导入自己的 .svwkey。",
                    AMBER,
                    AMBER_SOFT,
                );
                ui.add_space(8.0);
                if ui.add(theme::primary_button("前往身份与密钥")).clicked() {
                    self.tab = Tab::Keys;
                }
                return;
            }
            if self.identity.unlocked.is_some() {
                ui.horizontal(|ui| {
                    theme::pill_dot(ui, GREEN);
                    ui.label(
                        RichText::new("身份已解锁，可以直接打开文档。")
                            .size(13.0)
                            .color(GREEN),
                    );
                });
            } else {
                ui.label(
                    RichText::new("输入身份口令；点击“解密并打开”时会一并解锁。")
                        .size(12.5)
                        .color(MUTED),
                );
                ui.add_space(4.0);
                let response =
                    theme::password_field(ui, &mut self.identity.passphrase, "身份口令");
                let _ = response;
            }
            if let Some(error) = self.identity.error.clone() {
                ui.add_space(8.0);
                notice(ui, &error, RED, RED_SOFT);
            }
            if let Some(error) = self.viewer.error.clone() {
                ui.add_space(8.0);
                notice(ui, &error, RED, RED_SOFT);
            }
            ui.add_space(12.0);
            let can_try = !self.viewer.path_text.trim().is_empty();
            if ui
                .add_enabled(can_try, theme::primary_button("解密并打开（仅内存）"))
                .clicked()
            {
                self.open_selected(ctx);
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("打开后会先认证头部与清单，再逐块验证并解密。任何篡改、截断或追加都会导致拒绝。")
                    .size(11.5)
                    .color(FAINT),
            );
        });
    }

    fn loaded_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(session) = self.viewer.session.as_ref() else {
            return;
        };
        let name = session.manifest.name.clone();
        let size = session.manifest.size;
        let kind = session.document.kind;
        let page_count = session.document.page_count;
        let page = self.viewer.page;
        let mut close = false;

        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(name.as_str()).size(19.0).strong().color(TEXT),
                        )
                        .truncate(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        theme::chip(ui, kind.label(), TEAL, TEAL_SOFT);
                        theme::chip(ui, &human_size(size), SOFT_TEXT, CARD_ALT);
                        if kind == DocumentKind::Pdf {
                            theme::chip(ui, &format!("{page_count} 页"), SOFT_TEXT, CARD_ALT);
                        }
                        theme::chip(ui, "仅内存 · 禁止打印", AMBER, AMBER_SOFT);
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::secondary_button("关闭文档")).clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.viewer.close_document();
            return;
        }

        ui.add_space(14.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let mut new_page = self.viewer.page;
            let mut new_zoom = self.viewer.zoom;
            let mut changed = false;
            let mut jump_requested = false;
            match kind {
                DocumentKind::Pdf => {
                    ui.horizontal_wrapped(|ui| {
                        let prev = ui
                            .add_enabled(page > 0, theme::secondary_button("上一页"))
                            .clicked();
                        if prev {
                            new_page = new_page.saturating_sub(1);
                            self.viewer.jump_page = (new_page + 1).to_string();
                            self.viewer.jump_error = None;
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("第 {} / {} 页", new_page + 1, page_count))
                                .size(13.5)
                                .color(TEXT),
                        );
                        let next = ui
                            .add_enabled(
                                new_page + 1 < page_count,
                                theme::secondary_button("下一页"),
                            )
                            .clicked();
                        if next {
                            new_page += 1;
                            self.viewer.jump_page = (new_page + 1).to_string();
                            self.viewer.jump_error = None;
                            changed = true;
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("跳转至").size(12.5).color(MUTED));
                        let jump_response = ui.add(
                            egui::TextEdit::singleline(&mut self.viewer.jump_page)
                                .hint_text("页码")
                                .desired_width(52.0)
                                .margin(egui::Margin::symmetric(8, 6))
                                .font(egui::TextStyle::Body),
                        );
                        let jump_enter = jump_response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if jump_response.changed() {
                            self.viewer.jump_error = None;
                        }
                        let jump_clicked = ui.add(theme::secondary_button("跳转")).clicked();
                        if jump_enter || jump_clicked {
                            jump_requested = true;
                        }
                        ui.label(
                            RichText::new(format!("/ {page_count}"))
                                .size(12.0)
                                .color(FAINT),
                        );
                        ui.add_space(8.0);
                        if ui.add(theme::secondary_button("-")).clicked() {
                            new_zoom = (new_zoom - 0.25).max(0.5);
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", new_zoom * 100.0))
                                .size(13.0)
                                .color(MUTED),
                        );
                        if ui.add(theme::secondary_button("+")).clicked() {
                            new_zoom = (new_zoom + 0.25).min(3.0);
                            changed = true;
                        }
                        if ui.add(theme::ghost_button("适应宽度")).clicked()
                            && (new_zoom - 1.0).abs() > f32::EPSILON
                        {
                            new_zoom = 1.0;
                            changed = true;
                        }
                    });
                }
                DocumentKind::Image => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("缩放").size(13.0).color(MUTED));
                        if ui.add(theme::secondary_button("-")).clicked() {
                            new_zoom = (new_zoom - 0.25).max(0.25);
                            changed = true;
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", new_zoom * 100.0))
                                .size(13.0)
                                .color(MUTED),
                        );
                        if ui.add(theme::secondary_button("+")).clicked() {
                            new_zoom = (new_zoom + 0.25).min(4.0);
                            changed = true;
                        }
                        if ui.add(theme::ghost_button("适应宽度")).clicked() {
                            new_zoom = 1.0;
                            changed = true;
                        }
                    });
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("文本以只读方式显示，可拖选文本并按 Ctrl+C 复制。")
                                .size(12.5)
                                .color(MUTED),
                        );
                    });
                }
            }
            if jump_requested {
                match parse_page_jump(&self.viewer.jump_page, page_count) {
                    Ok(index) => {
                        self.viewer.jump_error = None;
                        self.viewer.jump_page = (index + 1).to_string();
                        if index != new_page {
                            new_page = index;
                            changed = true;
                        }
                    }
                    Err(message) => {
                        self.viewer.jump_error = Some(message);
                    }
                }
            }
            if let Some(message) = self.viewer.jump_error.as_ref() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(RichText::new(message.as_str()).size(12.0).color(RED)).wrap(),
                );
            }
            if changed {
                if new_page != self.viewer.page {
                    self.viewer.page = new_page;
                    self.viewer.pdf_texture = None;
                    self.viewer.pdf_render_failed = None;
                }
                if (new_zoom - self.viewer.zoom).abs() > f32::EPSILON {
                    self.viewer.zoom = new_zoom;
                    self.viewer.pdf_texture = None;
                    self.viewer.pdf_render_failed = None;
                }
                self.viewer.error = None;
            }
            theme::divider(ui);
            ui.add_space(6.0);
            if let Some(error) = self.viewer.error.clone() {
                notice(ui, &error, RED, RED_SOFT);
                return;
            }
            let available_width = ui.available_width().max(120.0);
            let available_height = ui.available_height().max(160.0);
            match kind {
                DocumentKind::Pdf => {
                    self.ensure_pdf_texture(ctx, available_width);
                    if let Some(error) = self.viewer.error.clone() {
                        notice(ui, &error, RED, RED_SOFT);
                        return;
                    }
                    let Some(texture) = self.viewer.pdf_texture.as_ref() else {
                        ui.label(RichText::new("正在渲染页面…").size(13.0).color(MUTED));
                        return;
                    };
                    let ppp = ctx.pixels_per_point();
                    let size = texture.texture.size();
                    let display = Vec2::new(size[0] as f32 / ppp, size[1] as f32 / ppp);
                    let padding = ((available_width - display.x) * 0.5).max(0.0);
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .max_height(available_height)
                        .show(ui, |ui| {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(padding);
                                ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                    texture.texture.id(),
                                    display,
                                )));
                            });
                            ui.add_space(12.0);
                        });
                }
                DocumentKind::Image => {
                    let Some(texture) = self.viewer.image_texture.as_ref() else {
                        notice(ui, "图片纹理不可用。", RED, RED_SOFT);
                        return;
                    };
                    let size = texture.size();
                    let width = size[0] as f32;
                    let height = size[1] as f32;
                    let scale = ((available_width * self.viewer.zoom) / width).min(6.0);
                    let display = Vec2::new(width * scale, height * scale);
                    let padding = ((available_width - display.x) * 0.5).max(0.0);
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .max_height(available_height)
                        .show(ui, |ui| {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(padding);
                                ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                    texture.id(),
                                    display,
                                )));
                            });
                            ui.add_space(12.0);
                        });
                }
                DocumentKind::Text => {
                    let Some(document) = self.viewer.session.as_ref() else {
                        return;
                    };
                    let Some(text) = document.document.text.as_ref() else {
                        notice(ui, "文本内容不可用。", RED, RED_SOFT);
                        return;
                    };
                    let font_size = 14.5;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(available_height)
                        .show(ui, |ui| {
                            egui::Frame::NONE
                                .fill(INPUT)
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::symmetric(18, 16))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(text.as_str())
                                                .size(font_size)
                                                .color(TEXT),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                }
                DocumentKind::Unsupported => {
                    notice(
                        ui,
                        "该类型不支持内嵌查看；SealView 不会调用外部应用。",
                        AMBER,
                        AMBER_SOFT,
                    );
                }
            }
        });
    }

    fn seal_tab(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("加密一个文件")
                    .size(18.0)
                    .strong()
                    .color(TEXT),
            );
            ui.label(
                RichText::new(
                    "文件内容会分块加密，原文件名与类型加密后写入清单。只需添加收件人公钥，本机无需私钥。",
                )
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(12.0);
            theme::section_label(ui, "源文件");
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 96.0).max(180.0);
                let response = theme::field_sized(
                    ui,
                    &mut self.sealer.input_text,
                    "选择要加密的文件",
                    field_width,
                );
                if response.changed() {
                    self.sealer.input_size = None;
                    self.sealer.error = None;
                }
                if ui.add(theme::secondary_button("选择…")).clicked() {
                    self.pick_seal_input();
                }
            });
            if let Some(size) = self.sealer.input_size {
                ui.label(
                    RichText::new(format!("源文件大小：{}", human_size(size)))
                        .size(11.5)
                        .color(FAINT),
                );
            }
            ui.add_space(6.0);
            theme::section_label(ui, "输出 .svw");
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 108.0).max(180.0);
                let response = theme::field_sized(
                    ui,
                    &mut self.sealer.output_text,
                    "输出容器路径",
                    field_width,
                );
                if response.changed() {
                    self.sealer.output_auto = false;
                }
                if ui.add(theme::secondary_button("另存为…")).clicked() {
                    self.pick_seal_output();
                }
            });
            ui.label(
                RichText::new(
                    "默认按时间戳命名，不在输出文件名中暴露原文件名。你可以改成任何不含敏感信息的名字。",
                )
                .size(11.5)
                .color(FAINT),
            );
            ui.add_space(6.0);
            ui.checkbox(
                &mut self.sealer.overwrite,
                RichText::new("覆盖已存在的输出文件").size(12.5).color(MUTED),
            );
        });

        ui.add_space(14.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("收件人公钥")
                        .size(16.0)
                        .strong()
                        .color(TEXT),
                );
                theme::chip(
                    ui,
                    &format!("{} 位", self.sealer.recipients.len()),
                    TEAL,
                    TEAL_SOFT,
                );
            });
            ui.label(
                RichText::new("可以添加多位收件人。每个公钥只对应一个密钥槽，所有收件人共享同一个随机内容密钥。")
                    .size(12.5)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            if self.sealer.recipients.is_empty() {
                theme::inner_card().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("尚未添加。请选择对方的 .svwpub 公钥文件。")
                            .size(12.5)
                            .color(FAINT),
                    );
                });
            } else {
                let mut remove = None;
                for (index, entry) in self.sealer.recipients.iter().enumerate() {
                    theme::inner_card().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(entry.recipient.label.as_str())
                                        .size(13.5)
                                        .strong()
                                        .color(TEXT),
                                );
                                ui.label(
                                    RichText::new(entry.recipient.fingerprint_display())
                                        .size(11.0)
                                        .color(MUTED),
                                );
                                if let Some(path) = entry.path.as_ref() {
                                    ui.label(
                                        RichText::new(path.display().to_string())
                                            .size(10.5)
                                            .color(FAINT),
                                    );
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.add(theme::ghost_button("移除")).clicked() {
                                    remove = Some(index);
                                }
                            });
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(index) = remove {
                    self.sealer.recipients.remove(index);
                }
            }
            ui.add_space(8.0);
            theme::section_label(ui, "添加收件人公钥文件");
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 186.0).max(180.0);
                let response = theme::field_sized(
                    ui,
                    &mut self.sealer.recipient_path,
                    "输入 .svwpub 路径，或点击“浏览…”",
                    field_width,
                );
                let enter = response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ui.add(theme::secondary_button("添加")).clicked() || enter {
                    self.add_recipient_from_text();
                }
                if ui.add(theme::secondary_button("浏览…")).clicked() {
                    self.pick_recipients();
                }
            });
            ui.label(
                RichText::new("公钥文件不包含私钥，可以安全复制和传递。")
                    .size(11.5)
                    .color(FAINT),
            );
        });

        if let Some(job) = self.sealer.job.as_ref() {
            ui.add_space(14.0);
            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("正在加密").size(16.0).strong().color(TEXT));
                let fraction = if job.total == 0 {
                    1.0
                } else {
                    (job.done as f32 / job.total as f32).clamp(0.0, 1.0)
                };
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .fill(ACCENT)
                        .desired_width(ui.available_width())
                        .show_percentage(),
                );
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        human_size(job.done),
                        human_size(job.total)
                    ))
                    .size(11.5)
                    .color(MUTED),
                );
            });
        }

        let report = self.sealer.report.clone();
        if let Some(report) = report.as_ref() {
            let output_text = report.output.display().to_string();
            let report_file_size = report.file_size;
            let report_chunk_count = report.chunk_count;
            let report_uuid = report.file_uuid.clone();
            ui.add_space(14.0);
            theme::card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("加密完成")
                        .size(17.0)
                        .strong()
                        .color(GREEN),
                );
                info_row(ui, "输出", &output_text);
                info_row(ui, "容器 ID", &report_uuid);
                info_row(
                    ui,
                    "原始大小",
                    &format!(
                        "{}（{} 字节），{} 个数据块",
                        human_size(report_file_size),
                        report_file_size,
                        report_chunk_count
                    ),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "把生成的 .svw 文件交给收件人，对方用对应私钥在 SealView 中打开。文件本机无法解密，除非你也是收件人。",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
                ui.add_space(8.0);
                if ui.add(theme::secondary_button("在查看器中打开")).clicked() {
                    self.tab = Tab::View;
                    self.set_view_path(report.output.clone());
                }
            });
        }

        if let Some(error) = self.sealer.error.clone() {
            ui.add_space(12.0);
            notice(ui, &error, RED, RED_SOFT);
        }

        ui.add_space(14.0);
        if self.sealer.job.is_some() {
            if ui
                .add_enabled(false, theme::primary_button("加密中…"))
                .clicked()
            {}
        } else if ui.add(theme::primary_button("开始加密")).clicked() {
            self.start_sealing(ctx);
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new("A 机器只需要公钥。加密完成后，即使本机也没有任何私钥可用于解密该文件。")
                .size(11.5)
                .color(FAINT),
        );
        if self.sealer.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn security_tab(&mut self, ui: &mut Ui) {
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("保护承诺")
                    .size(18.0)
                    .strong()
                    .color(TEXT),
            );
            ui.add_space(4.0);
            for text in [
                "明文只在 SealView 进程的内存与渲染纹理中存在，不写入临时文件、缓存目录或“最近打开”记录。",
                "PDF 由内嵌 PDFium 在 Rust 侧按页渲染为位图；图片由 Rust 解码；文本显示在原生界面中。文件内容不交给系统外部查看器或浏览器。",
                "文本查看器只读显示，但允许选中并复制（Ctrl+C）；PDF 和图片仍只以位图显示，界面不提供打印或明文导出按钮。",
                "认证容器头部、加密清单和每个数据块。篡改、缺块、乱序、截断和追加数据都会被拒绝。",
                "每个文件使用新的随机 X25519 临时密钥、随机 CEK 和随机 nonce；密钥槽支持多个收件人。",
                "身份私钥用 Argon2id（64 MiB、t=3）+ AES-256-GCM 加密保存，文件权限限制为仅当前用户可读写。",
                "锁定或退出会丢弃私钥、口令和文档会话，并释放页面纹理。这是会话级清理，不承诺对所有内存副本做到取证级擦除。窗口闲置 10 分钟会自动锁定。",
            ] {
                bullet(ui, "•", text, GREEN);
            }
        });
        ui.add_space(14.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("明确的边界")
                    .size(18.0)
                    .strong()
                    .color(AMBER),
            );
            ui.add_space(4.0);
            for text in [
                "不防截屏、翻拍、录屏、内存取证、swap/休眠文件或具有系统权限的恶意软件。当前版本未实现平台级禁止截图；文本排版/glyph 缓存与 GPU 显存中的派生副本也可能短暂存在。",
                "文本复制后会进入系统剪贴板，可能被剪贴板管理器、历史记录或其他应用读取、持久化；这部分不再由 SealView 控制。",
                "当前版本尚未实现发送者签名与可信公钥白名单：拿到收件人公钥的人都可以加密文件。只接受来自可信渠道的 .svw。",
                "容器头部会暴露密钥槽数量、收件人指纹短串和大致文件大小；不暴露原文件名与类型。",
                "PDF 在进程内解析。恶意构造的 PDF 仍可能触发 PDFium 漏洞；SealView 未实现沙箱或独立渲染进程。",
                "PDF 当前整文件解密到内存（上限 256 MiB）；文本上限 2 MiB；图片上限 256 MiB、8000 万像素。超出会明确拒绝。",
                "这是单机 GUI 的 MVP：打包和查看能力位于同一个程序中。生产部署建议拆分成只含公钥的打包端和只含私钥的查看端，并增加代码审计。",
                "没有云端、账号、自动更新或遥测；密钥与文件丢失后无法远程恢复。",
            ] {
                bullet(ui, "•", text, AMBER);
            }
        });
        ui.add_space(14.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("一个实际建议")
                    .size(16.0)
                    .strong()
                    .color(TEXT),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "“明文不落盘”保护的是正常文件系统与常见缓存中的明文残留，不是对内存和屏幕的绝对控制。若威胁模型包含内鬼截屏或内存抓取，需要叠加受控终端、平台防截屏、远程渲染或商业 DRM。",
                )
                .size(13.0)
                .color(MUTED),
            );
        });
    }
}

impl eframe::App for SealViewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let active = ctx.input(|input| !input.events.is_empty());
        if active {
            self.last_activity = Instant::now();
        }
        self.poll_sealing(ctx);
        self.handle_dropped(ctx);

        if (self.identity.unlocked.is_some() || self.viewer.session.is_some())
            && self.last_activity.elapsed() >= Duration::from_secs(self.idle_lock_seconds)
        {
            let idle = if self.idle_lock_seconds % 60 == 0 {
                format!("{} 分钟", self.idle_lock_seconds / 60)
            } else {
                format!("{} 秒", self.idle_lock_seconds)
            };
            let message = format!("已因 {idle}无操作自动锁定，私钥与文档会话已清除。");
            self.lock_identity(&message);
        }

        egui::SidePanel::left("sealview-sidebar")
            .resizable(false)
            .exact_width(216.0)
            .frame(
                egui::Frame::NONE
                    .fill(SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(18, 22)),
            )
            .show(ctx, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(28, 24)),
            )
            .show(ctx, |ui| self.central(ui, ctx));

        self.toast_overlay(ctx);

        if let Some(toast) = self.toast.as_ref() {
            if toast.at.elapsed() > Duration::from_secs(TOAST_SECONDS) {
                self.toast = None;
            }
        }
        if let Ok(mut timer) = self.timer_state.lock() {
            timer.needs_periodic =
                self.identity.unlocked.is_some() || self.viewer.session.is_some();
            timer.last_activity = self.last_activity;
            timer.idle_seconds = self.idle_lock_seconds;
            timer.toast_until = self
                .toast
                .as_ref()
                .map(|toast| toast.at + Duration::from_secs(TOAST_SECONDS));
        }
    }
}

fn sidebar_nav(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if selected {
        ACCENT_SOFT
    } else if response.hovered() {
        Color32::from_rgb(15, 28, 48)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 11.0, fill);
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 1.0, rect.center().y - 9.0),
            Vec2::new(3.0, 18.0),
        );
        ui.painter().rect_filled(bar, 2.0, ACCENT);
        ui.painter().circle_filled(
            egui::pos2(rect.left() + 22.0, rect.center().y),
            3.0,
            Color32::from_rgb(133, 177, 255),
        );
    } else {
        ui.painter().circle_stroke(
            egui::pos2(rect.left() + 22.0, rect.center().y),
            3.0,
            egui::Stroke::new(1.0_f32, FAINT),
        );
    }
    ui.painter().text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.5),
        if selected { TEXT } else { MUTED },
    );
    response.clicked()
}

fn notice(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(13, 10))
        .stroke(egui::Stroke::new(1.0_f32, fg.gamma_multiply(0.28)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::pill_dot(ui, fg);
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(TEXT)).wrap());
            });
        });
}

fn bullet(ui: &mut Ui, bullet: &str, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(bullet).size(13.0).color(color).strong());
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(MUTED)).wrap());
    });
    ui.add_space(5.0);
}

fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            Vec2::new(92.0, 18.0),
            egui::Label::new(RichText::new(label).size(12.0).color(FAINT)),
        );
        ui.add(egui::Label::new(RichText::new(value).size(12.5).color(TEXT)).wrap());
    });
}

/// Parse a 1-based page number typed by the user and return a 0-based index.
fn parse_page_jump(raw: &str, page_count: usize) -> Result<usize, String> {
    if page_count == 0 {
        return Err("当前文档没有可跳转的页面。".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("请输入要跳转的页码（1–{page_count}）。"));
    }
    let page: usize = trimmed
        .parse()
        .map_err(|_| format!("请输入数字页码（1–{page_count}）。"))?;
    if page == 0 || page > page_count {
        return Err(format!("页码超出范围，请输入 1–{page_count}。"));
    }
    Ok(page - 1)
}

fn short_fingerprint(fingerprint: &sealview_core::Fingerprint) -> String {
    let full = format_fingerprint(fingerprint);
    let groups: Vec<&str> = full.split(' ').collect();
    format!(
        "{} …",
        groups.iter().take(3).copied().collect::<Vec<_>>().join(" ")
    )
}

fn clear_secret(value: &mut String) {
    value.zeroize();
    value.clear();
}

fn auto_output_for(input: &Path) -> String {
    let parent = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    parent
        .join(format!("sealed-{stamp}.svw"))
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::parse_page_jump;

    #[test]
    fn parses_valid_page_numbers() {
        assert_eq!(parse_page_jump("1", 3), Ok(0));
        assert_eq!(parse_page_jump(" 3 ", 3), Ok(2));
        assert_eq!(parse_page_jump("2", 3), Ok(1));
    }

    #[test]
    fn rejects_invalid_page_numbers() {
        assert!(parse_page_jump("", 3).is_err());
        assert!(parse_page_jump("0", 3).is_err());
        assert!(parse_page_jump("4", 3).is_err());
        assert!(parse_page_jump("abc", 3).is_err());
        assert!(parse_page_jump("2", 0).is_err());
    }
}
