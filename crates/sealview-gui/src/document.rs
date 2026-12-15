use std::io::Cursor;
use std::path::PathBuf;

use eframe::egui::ColorImage;
use image::ImageReader;
use pdfium_render::prelude::{PdfColor, PdfRenderConfig, Pdfium};
use zeroize::Zeroizing;

pub const TEXT_VIEW_MAX_BYTES: u64 = 2 * 1024 * 1024;
pub const IMAGE_VIEW_MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_ALLOC: u64 = 512 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 80_000_000;
const MAX_PDF_RENDER_WIDTH: i32 = 5_000;
const MIN_PDF_RENDER_WIDTH: i32 = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Pdf,
    Image,
    Text,
    Unsupported,
}

impl DocumentKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pdf => "PDF 文档",
            Self::Image => "图片",
            Self::Text => "文本",
            Self::Unsupported => "不支持的类型",
        }
    }
}

pub fn classify(name: &str, mime: &str) -> DocumentKind {
    let mime = mime.to_ascii_lowercase();
    let lower = name.to_ascii_lowercase();
    if mime == "application/pdf" || lower.ends_with(".pdf") {
        return DocumentKind::Pdf;
    }
    if mime.starts_with("image/")
        || [
            ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tif", ".tiff",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return DocumentKind::Image;
    }
    if mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/json" | "application/xml" | "application/rtf"
        )
        || [
            ".txt", ".md", ".log", ".json", ".csv", ".xml", ".html", ".htm", ".rtf",
        ]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return DocumentKind::Text;
    }
    DocumentKind::Unsupported
}

pub struct LoadedDocument {
    pub kind: DocumentKind,
    pub text: Option<Zeroizing<String>>,
    pub image: Option<ColorImage>,
    pub pdf: Option<Zeroizing<Vec<u8>>>,
    pub page_count: usize,
    pub width: usize,
    pub height: usize,
}

impl std::fmt::Debug for LoadedDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedDocument")
            .field("kind", &self.kind)
            .field("page_count", &self.page_count)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Drop for LoadedDocument {
    fn drop(&mut self) {
        if let Some(image) = self.image.as_mut() {
            image.pixels.fill(eframe::egui::Color32::TRANSPARENT);
            image.pixels.clear();
            image.pixels.shrink_to_fit();
        }
    }
}

impl LoadedDocument {
    pub fn from_bytes(
        name: &str,
        mime: &str,
        data: &[u8],
        pdf_engine: Option<&PdfEngine>,
    ) -> Result<Self, String> {
        let kind = classify(name, mime);
        match kind {
            DocumentKind::Pdf => {
                let engine = pdf_engine.ok_or_else(|| {
                    "PDFium 未加载，无法内嵌渲染 PDF。请确认 libpdfium 位于程序目录。".to_string()
                })?;
                if !data.is_empty() && !data.windows(5).take(1024).any(|window| window == b"%PDF-")
                {
                    // PDFium also accepts leading garbage, but trusting the sender's
                    // extension for arbitrary binary data gives a confusing error.
                    return Err("清单标记为 PDF，但内容不是有效的 PDF 数据。".to_string());
                }
                let page_count = engine
                    .page_count(data)
                    .map_err(|e| format!("PDF 解析失败：{e}"))?;
                if page_count == 0 {
                    return Err("PDF 不含可显示的页面。".to_string());
                }
                let pdf = Zeroizing::new(data.to_vec());
                Ok(Self {
                    kind,
                    text: None,
                    image: None,
                    pdf: Some(pdf),
                    page_count,
                    width: 0,
                    height: 0,
                })
            }
            DocumentKind::Image => {
                let image = decode_image(data)?;
                let [w, h] = image.size;
                Ok(Self {
                    kind,
                    text: None,
                    image: Some(image),
                    pdf: None,
                    page_count: 0,
                    width: w,
                    height: h,
                })
            }
            DocumentKind::Text => {
                if data.len() as u64 > TEXT_VIEW_MAX_BYTES {
                    return Err(format!(
                        "文本文件为 {}，超过 {} 的内嵌查看上限。",
                        human_size(data.len() as u64),
                        human_size(TEXT_VIEW_MAX_BYTES)
                    ));
                }
                let text = decode_text(data)?;
                Ok(Self {
                    kind,
                    text: Some(text),
                    image: None,
                    pdf: None,
                    page_count: 0,
                    width: 0,
                    height: 0,
                })
            }
            DocumentKind::Unsupported => Err(
                "该类型不支持内嵌查看。为保证明文不落盘，SealView 不会调用系统外部查看器。"
                    .to_string(),
            ),
        }
    }
}

fn decode_text(data: &[u8]) -> Result<Zeroizing<String>, String> {
    let rest = if let Some(rest) = data.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        rest
    } else {
        data
    };
    if let Some(rest) = rest.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true).map(Zeroizing::new);
    }
    if let Some(rest) = rest.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false).map(Zeroizing::new);
    }
    String::from_utf8(rest.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| "文本不是有效的 UTF-8 或带 BOM 的 UTF-16，无法安全显示。".to_string())
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if bytes.len() % 2 != 0 {
        return Err("UTF-16 文本长度无效。".to_string());
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16(&units).map_err(|_| "UTF-16 文本包含无效代理对。".to_string())
}

fn decode_image(data: &[u8]) -> Result<ColorImage, String> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| format!("无法识别图片格式：{e}"))?;
    reader.limits(limits);
    let image = reader.decode().map_err(|e| format!("图片解码失败：{e}"))?;
    let (width, height) = (image.width(), image.height());
    if width as u64 * height as u64 > MAX_IMAGE_PIXELS {
        return Err("图片像素数量过大，拒绝解码。".to_string());
    }
    let rgba = image.to_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        rgba.as_raw(),
    ))
}

pub fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let value = bytes as f64;
    if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MiB", value / (KIB * KIB))
    } else {
        format!("{:.2} GiB", value / (KIB * KIB * KIB))
    }
}

pub struct PdfEngine {
    pdfium: Pdfium,
}

impl PdfEngine {
    /// Load PDFium from an explicit path, the program directory, or the
    /// development vendor directory. The caller decides what to show if this fails.
    pub fn load() -> Result<Self, String> {
        let path = find_pdfium_library().ok_or_else(|| {
            "未找到 PDFium 动态库。请将 libpdfium.so（Windows: pdfium.dll，macOS: libpdfium.dylib）放在程序目录，或设置 SEALVIEW_PDFIUM。".to_string()
        })?;
        let bindings = Pdfium::bind_to_library(&path)
            .map_err(|e| format!("无法加载 PDFium（{}）：{e}", path.display()))?;
        Ok(Self {
            pdfium: Pdfium::new(bindings),
        })
    }

    pub fn page_count(&self, data: &[u8]) -> Result<usize, String> {
        let document = self
            .pdfium
            .load_pdf_from_byte_slice(data, None)
            .map_err(|e| e.to_string())?;
        Ok(document.pages().len() as usize)
    }

    pub fn render_page(
        &self,
        data: &[u8],
        page_index: usize,
        target_width: i32,
    ) -> Result<ColorImage, String> {
        let document = self
            .pdfium
            .load_pdf_from_byte_slice(data, None)
            .map_err(|e| e.to_string())?;
        let page_count = document.pages().len() as usize;
        if page_index >= page_count {
            return Err("页码超出范围。".to_string());
        }
        let page = document
            .pages()
            .get(page_index as u16)
            .map_err(|e| e.to_string())?;
        let width = target_width.clamp(MIN_PDF_RENDER_WIDTH, MAX_PDF_RENDER_WIDTH);
        let config = PdfRenderConfig::new()
            .set_target_width(width)
            .clear_before_rendering(true)
            .set_clear_color(PdfColor::WHITE);
        let bitmap = page
            .render_with_config(&config)
            .map_err(|e| format!("PDF 页面渲染失败：{e}"))?;
        let (w, h) = (bitmap.width() as usize, bitmap.height() as usize);
        let rgba = bitmap.as_rgba_bytes();
        if rgba.len() != w * h * 4 {
            return Err("PDF 渲染结果尺寸异常。".to_string());
        }
        Ok(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
    }
}

fn find_pdfium_library() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("SEALVIEW_PDFIUM") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let names = pdfium_library_names();
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
            let mut current = dir;
            for _ in 0..4 {
                if let Some(parent) = current.parent() {
                    roots.push(parent.to_path_buf());
                    current = parent;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    for root in roots {
        for name in &names {
            for candidate in [
                root.join(name),
                root.join("lib").join(name),
                root.join("vendor/pdfium/lib").join(name),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn pdfium_library_names() -> Vec<&'static str> {
    if cfg!(target_os = "windows") {
        vec!["pdfium.dll"]
    } else if cfg!(target_os = "macos") {
        vec!["libpdfium.dylib"]
    } else {
        vec!["libpdfium.so"]
    }
}

pub const PDF_VIEW_MAX_BYTES: u64 = 256 * 1024 * 1024;

pub fn max_view_bytes(kind: DocumentKind) -> u64 {
    match kind {
        DocumentKind::Pdf => PDF_VIEW_MAX_BYTES,
        DocumentKind::Image => IMAGE_VIEW_MAX_BYTES,
        DocumentKind::Text => TEXT_VIEW_MAX_BYTES,
        DocumentKind::Unsupported => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_supported_types() {
        assert_eq!(
            classify("a.pdf", "application/octet-stream"),
            DocumentKind::Pdf
        );
        assert_eq!(classify("a.bin", "image/png"), DocumentKind::Image);
        assert_eq!(classify("a.txt", "text/plain"), DocumentKind::Text);
        assert_eq!(
            classify("a.zip", "application/zip"),
            DocumentKind::Unsupported
        );
    }

    #[test]
    fn decodes_utf8_and_utf16_text() {
        assert_eq!(decode_text(b"hello").unwrap().as_str(), "hello");
        assert_eq!(decode_text(b"\xEF\xBB\xBFhello").unwrap().as_str(), "hello");
        assert_eq!(
            decode_text(&[0xFF, 0xFE, b'h', 0, b'i', 0])
                .unwrap()
                .as_str(),
            "hi"
        );
        assert!(decode_text(&[0xFF, 0xFE, 0x41]).is_err());
    }

    #[test]
    fn pdfium_renders_when_the_library_is_available() {
        let engine = match PdfEngine::load() {
            Ok(engine) => engine,
            Err(error) => {
                eprintln!("skipping PDFium smoke test: {error}");
                return;
            }
        };
        let bytes = include_bytes!("../../../demo/samples/security-briefing.pdf");
        assert_eq!(engine.page_count(bytes).unwrap(), 3);
        let image = engine.render_page(bytes, 0, 800).unwrap();
        assert!(image.size[0] > 0);
        assert!(image.size[1] > 0);
    }
}
