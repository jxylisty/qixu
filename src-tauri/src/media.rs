use super::*;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::{
    io::{Cursor, Read},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tauri::ipc::Response;

// Keep the disk cache bounded without walking it for every thumbnail.
pub fn trim_cache(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut cached = Vec::new();
    let mut total = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|f| f.is_file()) || catalog::ext(&path) != "thumb" {
            continue;
        }
        let Ok(info) = entry.metadata() else { continue };
        total += info.len();
        cached.push((modified(&info), info.len(), path));
    }
    if total <= 768 * 1024 * 1024 {
        return;
    }
    cached.sort_unstable_by_key(|v| v.0);
    for (_, bytes, path) in cached {
        if fs::remove_file(path).is_ok() {
            total -= bytes
        }
        if total <= 640 * 1024 * 1024 {
            break;
        }
    }
}
pub fn ffmpeg() -> Option<&'static PathBuf> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| {
        let beside = std::env::current_exe().ok()?.with_file_name("ffmpeg.exe");
        std::iter::once(beside)
            .chain(
                std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join("ffmpeg.exe")),
            )
            .find(|p| p.is_file())
    })
    .as_ref()
}
pub fn decode(path: &Path) -> Result<DynamicImage> {
    decode_reader(ImageReader::open(path)?.with_guessed_format()?)
}

fn decode_reader<R: std::io::BufRead + std::io::Seek>(
    mut reader: ImageReader<R>,
) -> Result<DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(240 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    if decoder.total_bytes() > 220 * 1024 * 1024 {
        bail!("图片尺寸过大")
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder)?;
    if let Some(o) = orientation {
        img.apply_orientation(o)
    }
    Ok(img)
}
pub fn archive_image(data: Vec<u8>, mode: &str) -> Result<Vec<u8>> {
    let image = decode_reader(ImageReader::new(Cursor::new(data)).with_guessed_format()?)?;
    let size = match mode {
        "full" => 4096,
        "hover" => 1280,
        _ => 480,
    };
    let mut out = Cursor::new(Vec::new());
    image
        .thumbnail(size.min(image.width()), size.min(image.height()))
        .write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}
fn frame(path: &Path, target: &Path, side: u32, video: bool) -> Result<Vec<u8>> {
    let Some(exe) = ffmpeg() else {
        bail!("请把 FFmpeg 放到程序旁或加入 PATH")
    };
    for seek in [true, false] {
        let mut cmd = Command::new(exe);
        cmd.creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-nostdin",
                "-v",
                "error",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file",
                "-y",
            ]);
        if seek && video {
            cmd.args(["-ss", "1"]);
        }
        let mut child = cmd
            .arg("-i")
            .arg(path)
            .args([
                "-an",
                "-sn",
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={side}:{side}:force_original_aspect_ratio=decrease"),
                "-threads",
                "1",
                "-q:v",
                "3",
                "-f",
                "image2",
                "-c:v",
                "mjpeg",
            ])
            .arg(target)
            .spawn()?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                if status.success() {
                    if let Ok(data) = fs::read(target) {
                        if !data.is_empty() {
                            return Ok(data);
                        }
                    }
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("提取画面超时")
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !video {
            break;
        }
    }
    bail!("无法解码画面")
}
fn load(e: &Engine, p: PathBuf, mode: &str) -> Result<Vec<u8>> {
    let m = fs::metadata(&p)?;
    if !m.is_file() {
        bail!("请选择文件")
    }
    let ext = catalog::ext(&p);
    let kind = catalog::kind(&ext);
    if matches!(mode, "text" | "text-pane") {
        let max = if mode == "text-pane" { 64 } else { 512 };
        let mut data = Vec::new();
        fs::File::open(p)?.take(max * 1024).read_to_end(&mut data)?;
        return Ok(data);
    }
    if matches!(mode, "pdf" | "pdf-pane") && ext == "pdf" {
        if mode == "pdf-pane" && m.len() > 32 * 1024 * 1024 {
            bail!("PDF 超过 32 MB，请使用全屏查看或系统打开")
        }
        if m.len() > 100 * 1024 * 1024 {
            bail!("PDF 超过 100 MB，请在系统中打开")
        }
        return Ok(fs::read(p)?);
    }
    if !matches!(kind, "image" | "video") {
        bail!("不支持此格式")
    }
    if ext == "svg" {
        if m.len() > 8 * 1024 * 1024 {
            bail!("SVG 超过 8 MB")
        }
        return Ok(fs::read(p)?);
    }
    let side = match mode {
        "full" => 4096,
        "hover" => 1280,
        _ => 480,
    };
    if mode == "full"
        && m.len() < 40 * 1024 * 1024
        && matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "avif" | "ico"
        )
    {
        return Ok(fs::read(p)?);
    }
    let key = blake3::hash(
        format!("{}|{}|{}|{}", path_string(&p), m.len(), modified(&m), side).as_bytes(),
    )
    .to_hex();
    let file = e.cache.join(format!("{key}.thumb"));
    if side <= 480 {
        if let Ok(data) = fs::read(&file) {
            if !data.is_empty() {
                return Ok(data);
            }
        }
    }
    let tmp = e.cache.join(format!("{key}-{}.tmp", now()));
    let data = if kind == "video" || matches!(ext.as_str(), "heic" | "heif" | "avif") {
        let result = frame(&p, &tmp, side, kind == "video");
        let _ = fs::remove_file(&tmp);
        result?
    } else {
        let img = decode(&p)?;
        let small = if img.width() > side || img.height() > side {
            img.thumbnail(side, side)
        } else {
            img
        };
        let mut out = Cursor::new(Vec::new());
        if small.color().has_alpha() {
            small.write_to(&mut out, image::ImageFormat::Png)?
        } else {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
                .encode_image(&small.to_rgb8())?
        }
        out.into_inner()
    };
    if side <= 480 && fs::write(&tmp, &data).is_ok() && fs::rename(&tmp, &file).is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(data)
}
#[tauri::command]
pub async fn dimensions(engine: State<'_, Shared>, path: String) -> Reply<(u32, u32)> {
    let _permit = engine
        .media
        .acquire()
        .await
        .map_err(|err| err.to_string())?;
    work(move || {
        let p = local(&path)?;
        if catalog::kind(&catalog::ext(&p)) != "image" {
            bail!("仅支持图片")
        }
        // Read the header, never decode the original for the properties panel.
        let mut decoder = ImageReader::open(p)?
            .with_guessed_format()?
            .into_decoder()?;
        let (w, h) = decoder.dimensions();
        let swap = decoder.orientation().is_ok_and(|o| o.to_exif() >= 5);
        Ok(if swap { (h, w) } else { (w, h) })
    })
    .await
}
#[tauri::command]
pub async fn preview(engine: State<'_, Shared>, path: String, mode: String) -> Reply<Response> {
    let e = engine.inner().clone();
    let _permit = e.media.acquire().await.map_err(|err| err.to_string())?;
    let app = e.clone();
    work(move || {
        let bytes = match archive::split(&path) {
            Some((raw, inner)) => archive::preview(raw, inner, &mode)?,
            None => load(&app, local(&path)?, &mode)?,
        };
        Ok(Response::new(bytes))
    })
    .await
}
#[tauri::command]
pub async fn stream(app: tauri::AppHandle, path: String) -> Reply<String> {
    work(move || {
        let p = local(&path)?;
        if !matches!(catalog::kind(&catalog::ext(&p)), "video" | "audio") {
            bail!("不支持播放此类型")
        }
        app.asset_protocol_scope().allow_file(&p)?;
        Ok(path_string(&p))
    })
    .await
}
#[tauri::command]
pub async fn storage(engine: State<'_, Shared>, clear: bool) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || {
        let mut size = 0;
        let mut count = 0;
        for entry in fs::read_dir(&e.cache)?.flatten() {
            let p = entry.path();
            if catalog::ext(&p) != "thumb" || !entry.file_type()?.is_file() {
                continue;
            }
            if clear && fs::remove_file(&p).is_ok() {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                size += meta.len();
                count += 1
            }
        }
        Ok(json!({"size":size,"count":count,"db":e.db,"dbSize":fs::metadata(&e.db)?.len()}))
    })
    .await
}
