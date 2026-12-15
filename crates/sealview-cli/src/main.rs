use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use sealview_core::container::{inspect_file, seal_file, ContainerSession, SealOptions};
use sealview_core::format::{MAX_CHUNK_SIZE, MIN_CHUNK_SIZE};
use sealview_core::keys::{
    format_fingerprint, generate_identity, unlock_identity, write_identity_file,
    write_public_key_file, IdentityFile, Recipient,
};
use sealview_core::{Error, DEFAULT_CHUNK_SIZE};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "sealview",
    version,
    about = "SealView：用收件人公钥加密文件，生成只能由专用查看器打开的 .svw 容器",
    long_about = "SealView 使用 X25519 HPKE + AES-256-GCM 混合加密。\n\n打包方只需要收件人公钥；查看方持有对应的私钥身份文件。\n本工具不会导出明文。请在 GUI 查看器中运行时解密查看。"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 生成新的 X25519 身份（私钥经 Argon2id + AES-256-GCM 口令加密）
    Keygen {
        /// 身份显示名称（会放进公钥文件）
        #[arg(long)]
        label: String,
        /// 输出私钥身份文件，建议使用 .svwkey
        #[arg(long)]
        out: PathBuf,
        /// 输出公钥文件；默认与私钥同目录同名，扩展名为 .svwpub
        #[arg(long)]
        public_out: Option<PathBuf>,
        /// 覆盖已存在的输出文件
        #[arg(long)]
        force: bool,
        /// 从指定环境变量读取口令（用于自动化；普通使用建议交互输入）
        #[arg(long, value_name = "VAR")]
        passphrase_env: Option<String>,
    },
    /// 用收件人公钥流式加密文件
    Seal {
        /// 要加密的源文件
        input: PathBuf,
        /// 输出 .svw 文件；省略时生成 sealed-<时间戳>.svw，避免通过文件名泄露原文件名
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// 收件人公钥文件，可重复指定
        #[arg(long = "recipient", required = true, value_name = "FILE")]
        recipients: Vec<PathBuf>,
        /// 分块大小（字节），默认 262144
        #[arg(long, default_value_t = DEFAULT_CHUNK_SIZE)]
        chunk_size: u32,
        /// 覆盖已存在的输出文件
        #[arg(long)]
        force: bool,
    },
    /// 不持有密钥，仅检查容器头部与结构
    Inspect {
        /// .svw 容器
        input: PathBuf,
    },
    /// 用私钥解锁并校验整个容器（不会输出明文）
    Verify {
        /// .svw 容器
        input: PathBuf,
        /// 私钥身份文件（.svwkey）
        #[arg(long)]
        identity: PathBuf,
        /// 从指定环境变量读取口令
        #[arg(long, value_name = "VAR")]
        passphrase_env: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("\n错误：{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> sealview_core::Result<()> {
    match cli.command {
        Command::Keygen {
            label,
            out,
            public_out,
            force,
            passphrase_env,
        } => {
            guard_output(&out, force)?;
            let public_out = public_out.unwrap_or_else(|| out.with_extension("svwpub"));
            guard_output(&public_out, force)?;
            let passphrase = read_passphrase(passphrase_env.as_deref(), true)?;
            if passphrase.chars().count() < 8 {
                return Err(Error::Other("新口令至少需要 8 个字符"));
            }
            let (identity, public) = generate_identity(&label, &passphrase)?;
            if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            if let Some(parent) = public_out.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            write_identity_file(&out, &identity)?;
            write_public_key_file(&public_out, &public)?;
            println!("已生成身份：{}", identity.label);
            println!(
                "指纹：{}",
                format_fingerprint(&public.recipient()?.fingerprint)
            );
            println!(
                "私钥身份文件（请妥善备份，丢失后无法解密）：{}",
                out.display()
            );
            println!("公钥文件（可安全发给打包方）：{}", public_out.display());
            Ok(())
        }
        Command::Seal {
            input,
            output,
            recipients,
            chunk_size,
            force,
        } => {
            let output = output.unwrap_or_else(|| {
                let parent = input
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                parent.join(format!("sealed-{stamp}.svw"))
            });
            if output.exists() && !force {
                return Err(Error::AlreadyExists);
            }
            if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
                return Err(Error::InvalidContainer("块大小超出允许范围"));
            }
            let parsed_recipients = read_recipients(&recipients)?;
            let options = SealOptions {
                chunk_size,
                overwrite: force,
                created_at: 0,
            };
            let mut last_percent = 101u8;
            eprintln!(
                "正在加密 {} 个收件人密钥槽，文件 {} 字节…",
                parsed_recipients.len(),
                fs::metadata(&input).map(|m| m.len()).unwrap_or(0)
            );
            let report = seal_file(
                &input,
                &output,
                &parsed_recipients,
                &options,
                &mut |done, total| {
                    let percent = if total == 0 {
                        100
                    } else {
                        ((done.min(total) as f64 / total as f64) * 100.0) as u8
                    };
                    if percent != last_percent {
                        eprint!("\r加密进度：{percent:3}%");
                        last_percent = percent;
                    }
                },
            )?;
            eprintln!("\r加密完成。          ");
            println!("输出：{}", report.output.display());
            println!("容器 ID：{}", report.file_uuid);
            println!(
                "原始大小：{} 字节，分块数：{}",
                report.file_size, report.chunk_count
            );
            Ok(())
        }
        Command::Inspect { input } => {
            let info = inspect_file(&input)?;
            println!("格式：SealView SVW1 / 版本 1 / 套件 X25519-HPKE-AES256GCM");
            println!("容器 ID：{}", info.header.file_uuid_hex());
            println!("文件大小：{} 字节", info.file_len);
            println!("分块大小：{} 字节", info.header.chunk_size);
            println!("密钥槽：{} 个", info.header.slots.len());
            for (index, slot) in info.header.slots.iter().enumerate() {
                println!(
                    "  [{}] 收件人指纹 {}",
                    index + 1,
                    format_fingerprint(&slot.fingerprint)
                );
            }
            println!("头部长度：{} 字节", info.header_len);
            println!("加密清单长度：{} 字节", info.manifest_ct_len);
            println!("提示：没有对应私钥时，无法看到原文件名、类型、大小与内容。");
            Ok(())
        }
        Command::Verify {
            input,
            identity,
            passphrase_env,
        } => {
            let identity_bytes = fs::read(&identity)?;
            let identity_file = IdentityFile::parse(&identity_bytes)?;
            let passphrase = read_passphrase(passphrase_env.as_deref(), false)?;
            let passphrase = Zeroizing::new(passphrase);
            let unlocked = unlock_identity(&identity_file, &passphrase)?;
            let mut session = ContainerSession::open(&input, &unlocked)?;
            eprintln!("已解锁身份：{}，开始校验所有数据块…", unlocked.label);
            session.verify_all()?;
            println!("校验通过。");
            println!("原始文件名：{}", session.manifest.name);
            println!("MIME：{}", session.manifest.mime);
            println!("原始大小：{} 字节", session.manifest.size);
            println!("分块数：{}", session.manifest.chunk_count);
            println!("容器 ID：{}", session.file_uuid_hex());
            if session.manifest.sender.is_empty() {
                println!("发送者标识：（未设置）");
            } else {
                println!("发送者标识：{}", session.manifest.sender);
            }
            println!("说明：已验证完整性和可解密性，未向磁盘写入明文。");
            Ok(())
        }
    }
}

fn guard_output(path: &Path, force: bool) -> sealview_core::Result<()> {
    if path.exists() && !force {
        return Err(Error::AlreadyExists);
    }
    if path.is_dir() {
        return Err(Error::Other("输出路径是一个目录"));
    }
    Ok(())
}

fn read_recipients(paths: &[PathBuf]) -> sealview_core::Result<Vec<Recipient>> {
    path::recipients(paths)
}

mod path {
    use super::*;
    pub fn recipients(paths: &[PathBuf]) -> sealview_core::Result<Vec<Recipient>> {
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            let bytes = fs::read(path)?;
            let recipient = Recipient::parse_file(&bytes)?;
            out.push(recipient);
        }
        Ok(out)
    }
}

fn read_passphrase(
    env_var: Option<&str>,
    confirm: bool,
) -> sealview_core::Result<Zeroizing<String>> {
    if let Some(name) = env_var {
        let value = std::env::var(name).map_err(|_| Error::Other("无法读取口令环境变量"))?;
        return Ok(Zeroizing::new(value));
    }
    let first = rpassword::prompt_password("请输入口令：")
        .map_err(|_| Error::Other("无法从终端读取口令"))?;
    if confirm {
        let second = rpassword::prompt_password("请再次输入口令：")
            .map_err(|_| Error::Other("无法从终端读取口令"))?;
        if first != second {
            return Err(Error::Other("两次输入的口令不一致"));
        }
    }
    Ok(Zeroizing::new(first))
}
