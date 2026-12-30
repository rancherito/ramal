//! Imágenes para la vista previa. Se decodifican en segundo plano y se reducen
//! enseguida: solo queda en memoria lo que cabe en pantalla.

use crate::git::cmd;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Por encima de esto no se abre: se informa el peso y nada más.
pub const MAX_BYTES: u64 = 40 << 20;
const MAX_ALLOC: u64 = 512 << 20;

#[derive(Clone, PartialEq)]
pub struct Picture {
    /// Medidas del archivo original.
    pub full: (u32, u32),
    pub bytes: u64,
    /// Versión reducida, RGBA.
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// Una versión de la imagen: decodificada, o el motivo por el que no se ve.
pub type Side = Option<Result<Picture, String>>;

pub fn is_image(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff")
}

pub fn decode(data: &[u8], max: u32) -> Result<Picture, String> {
    if data.starts_with(b"version https://git-lfs") {
        return Err("Está en Git LFS y aún no se ha descargado".into());
    }
    // Ningún formato de imagen admitido empieza con «<».
    if data.trim_ascii_start().starts_with(b"<") || data.starts_with(b"\xef\xbb\xbf<") {
        let bad = || "No se pudo dibujar el SVG".to_owned();
        let (f, full) = crate::av::svg(data, max as usize).ok_or_else(bad)?;
        return Ok(Picture { full, bytes: data.len() as u64, size: f.size, rgba: f.rgba });
    }
    let run = || -> image::ImageResult<Picture> {
        let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(MAX_ALLOC);
        reader.limits(limits);
        let mut dec = reader.into_decoder()?;
        let turn = dec.orientation()?;
        let mut img = DynamicImage::from_decoder(dec)?;
        img.apply_orientation(turn);
        let full = (img.width(), img.height());
        if full.0 > max || full.1 > max {
            img = img.thumbnail(max, max);
        }
        let img = img.into_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        Ok(Picture { full, bytes: data.len() as u64, size, rgba: img.into_raw() })
    };
    run().map_err(|e| format!("No se pudo abrir la imagen: {e}"))
}

const CHILD: &str = "--decode-image";

/// Si este proceso se lanzó solo para leer un archivo multimedia, lo hace y termina.
/// Debe ser lo primero que ejecute cada binario que muestre imágenes.
pub fn serve() {
    let mut args = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned());
    match args.next().as_deref() {
        Some(CHILD) => {}
        Some(PROBE) => {
            let done = std::env::args_os().nth(2).map(|p| serve_probe(Path::new(&p)));
            std::process::exit(i32::from(!matches!(done, Some(Ok(())))));
        }
        _ => return,
    }
    let max = args.next().and_then(|m| m.parse().ok()).unwrap_or(1);
    let mut data = Vec::new();
    let read = std::io::stdin().take(MAX_BYTES + 1).read_to_end(&mut data);
    let mut out = std::io::stdout().lock();
    let done = match read.map_err(|e| e.to_string()).and_then(|_| decode(&data, max)) {
        Ok(p) => {
            let head = [p.full.0, p.full.1, p.size[0] as u32, p.size[1] as u32];
            let head: Vec<u8> = head.iter().flat_map(|n| n.to_le_bytes()).collect();
            out.write_all(b"+").and_then(|()| out.write_all(&head)).and_then(|()| out.write_all(&p.rgba))
        }
        Err(e) => out.write_all(b"-").and_then(|()| out.write_all(e.as_bytes())),
    };
    std::process::exit(i32::from(done.and_then(|()| out.flush()).is_err()));
}

/// Decodifica en otro proceso: una imagen maliciosa o dañada no puede cerrar la
/// app, y la memoria que pide una foto grande vuelve al sistema enseguida.
fn decode_apart(data: &[u8], max: u32) -> Result<Picture, String> {
    let run = || -> std::io::Result<Vec<u8>> {
        let mut c = Command::new(std::env::current_exe()?);
        c.args([CHILD, &max.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        let mut child = c.spawn()?;
        // Responde solo tras leerlo todo, así que no hay bloqueo mutuo.
        let sent = child.stdin.take().map(|mut i| i.write_all(data));
        let out = child.wait_with_output()?;
        sent.transpose()?;
        Ok(out.stdout)
    };
    let out = run().map_err(|e| format!("No se pudo abrir la imagen: {e}"))?;
    parse(&out, data.len() as u64).unwrap_or_else(|| Err("La imagen está dañada".into()))
}

fn parse(out: &[u8], bytes: u64) -> Option<Result<Picture, String>> {
    let (tag, rest) = out.split_first()?;
    if *tag == b'-' {
        return Some(Err(String::from_utf8_lossy(rest).into_owned()));
    }
    let (head, rgba) = rest.split_at_checked(16)?;
    let n: Vec<u32> = head.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let size = [n[2] as usize, n[3] as usize];
    (rgba.len() == size[0] * size[1] * 4)
        .then(|| Ok(Picture { full: (n[0], n[1]), bytes, size, rgba: rgba.to_vec() }))
}

fn too_big(n: u64) -> Option<String> {
    (n > MAX_BYTES).then(|| format!("Pesa {} MB: es demasiado grande para la vista previa", n >> 20))
}

/// De dónde se lee una versión del archivo.
pub enum Source {
    /// `commit:ruta`
    Git(PathBuf, String),
    /// Ruta en disco, relativa al repositorio.
    Disk(PathBuf, String),
}

/// Ruta en disco, sin seguir las que salgan del repositorio.
fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let path = root.join(rel).canonicalize().ok()?;
    (path.starts_with(root.canonicalize().ok()?) && path.is_file()).then_some(path)
}

fn blob_size(root: &Path, spec: &str) -> Option<u64> {
    cmd::read_text(root, &["cat-file", "-s", spec]).ok()?.parse().ok()
}

pub fn image(src: Source, max: u32) -> Side {
    let data = match src {
        Source::Git(root, spec) => {
            if let Some(e) = too_big(blob_size(&root, &spec)?) {
                return Some(Err(e));
            }
            cmd::read(&root, &["cat-file", "blob", &spec]).ok()?
        }
        Source::Disk(root, rel) => {
            let path = inside(&root, &rel)?;
            if let Some(e) = too_big(path.metadata().ok()?.len()) {
                return Some(Err(e));
            }
            std::fs::read(path).ok()?
        }
    };
    Some(decode_apart(&data, max))
}

// ------------------------------------------------------------- audio y video

/// Un SVG es texto: su diff se ve como código, y dibujado si se pide.
pub fn is_svg(path: &str) -> bool {
    cfg!(target_os = "macos") && has_ext(path, &["svg"])
}

/// Una versión anterior se saca de Git a disco; más grande que esto, no.
const MAX_EXTRACT: u64 = 300 << 20;

pub fn is_video(path: &str) -> bool {
    has_ext(path, &["mp4", "m4v", "mov", "webm", "mkv", "avi"])
}

pub fn is_audio(path: &str) -> bool {
    has_ext(path, &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "ogg", "opus"])
}

fn has_ext(path: &str, list: &[&str]) -> bool {
    path.rsplit_once('.').is_some_and(|x| list.contains(&x.1.to_ascii_lowercase().as_str()))
}

pub struct Clip {
    pub path: PathBuf,
    pub bytes: u64,
    pub seconds: Option<f64>,
    pub frame: Option<Picture>,
    /// Copia temporal, si vino de Git: se borra con la vista previa.
    _temp: Option<Temp>,
}

pub type ClipSide = Option<Result<Clip, String>>;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("ramal-media-{}", std::process::id()))
}

/// Borra las copias temporales al cerrar la app.
pub fn clean() {
    let _ = std::fs::remove_dir_all(temp_dir());
}

/// Copia propia para otro programa: sigue ahí aunque se cambie de archivo.
pub fn keep(clip: &Clip) -> PathBuf {
    let Some(t) = &clip._temp else { return clip.path.clone() };
    let name = format!("abierto-{}", t.0.file_name().unwrap_or_default().to_string_lossy());
    let to = t.0.with_file_name(name);
    match std::fs::hard_link(&t.0, &to) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => clip.path.clone(),
        _ => to,
    }
}

pub fn clip(src: Source) -> ClipSide {
    let (path, temp) = match src {
        Source::Disk(root, rel) => (inside(&root, &rel)?, None),
        Source::Git(root, spec) => {
            let n = blob_size(&root, &spec)?;
            if n > MAX_EXTRACT {
                return Some(Err(format!("Pesa {} MB: es demasiado grande para sacarla de Git", n >> 20)));
            }
            let t = match extract(&root, &spec) {
                Ok(t) => t,
                Err(e) => return Some(Err(format!("No se pudo leer: {e}"))),
            };
            (t.0.clone(), Some(t))
        }
    };
    let bytes = path.metadata().ok()?.len();
    let mut head = [0u8; 26];
    let lfs = std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head)).is_ok()
        && head.starts_with(b"version https://git-lfs");
    if lfs {
        return Some(Err("Está en Git LFS y aún no se ha descargado".into()));
    }
    let (seconds, frame) = probe_apart(&path);
    Some(Ok(Clip { path, bytes, seconds, frame, _temp: temp }))
}

/// Va directo a un archivo, sin pasar por la memoria.
fn extract(root: &Path, spec: &str) -> std::io::Result<Temp> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = temp_dir();
    std::fs::create_dir_all(&dir)?;
    let ext = spec.rsplit_once('.').map_or("bin", |x| x.1);
    let t = Temp(dir.join(format!("{}.{ext}", NEXT.fetch_add(1, Ordering::Relaxed))));
    let file = std::fs::File::create(&t.0)?;
    let mut c = Command::new(cmd::git_exe());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let ok = c.current_dir(root).args(["cat-file", "blob", spec]).stdin(Stdio::null()).stdout(file).stderr(Stdio::null());
    if ok.status()?.success() { Ok(t) } else { Err(std::io::Error::other("git no encontró esa versión")) }
}

const PROBE: &str = "--probe-media";

/// Igual que las imágenes: el archivo se abre en otro proceso.
fn probe_apart(path: &Path) -> (Option<f64>, Option<Picture>) {
    if !crate::av::PLAYS {
        return (None, None);
    }
    let run = || {
        let mut c = Command::new(std::env::current_exe().ok()?);
        c.arg(PROBE).arg(path).stdin(Stdio::null()).stderr(Stdio::null());
        let out = c.output().ok()?.stdout;
        let (s, rest) = out.split_at_checked(8)?;
        let s = f64::from_le_bytes(s.try_into().ok()?);
        Some(((s > 0.0).then_some(s), parse(rest, 0).and_then(Result::ok)))
    };
    run().unwrap_or_default()
}

fn serve_probe(path: &Path) -> std::io::Result<()> {
    let p = crate::av::probe(path, is_video(&path.to_string_lossy()), 1280);
    let mut out = std::io::stdout().lock();
    out.write_all(&p.seconds.unwrap_or(0.0).to_le_bytes())?;
    if let Some(f) = p.frame {
        out.write_all(b"+")?;
        for n in [p.full.0, p.full.1, f.size[0] as u32, f.size[1] as u32] {
            out.write_all(&n.to_le_bytes())?;
        }
        out.write_all(&f.rgba)?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_and_survives_damage() {
        let mut png = Vec::new();
        DynamicImage::new_rgba8(3000, 1000).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let p = decode(&png, 600).unwrap();
        assert_eq!((p.full, p.size, p.rgba.len()), ((3000, 1000), [600, 200], 600 * 200 * 4));
        for n in [0, 8, 40, png.len() / 2] {
            assert!(decode(&png[..n], 600).is_err(), "{n}");
        }
        assert!(decode(b"version https://git-lfs.github.com/spec/v1", 9).err().unwrap().contains("LFS"));
    }

    #[test]
    fn child_answers_are_checked() {
        let ok = [&b"+"[..], &[9, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0], &[1, 2, 3, 4]].concat();
        assert_eq!(parse(&ok, 7).unwrap().ok().unwrap().full, (9, 9));
        assert!((0..ok.len()).all(|n| parse(&ok[..n], 7).is_none()));
        assert_eq!(parse(b"-mal", 7).unwrap().err().as_deref(), Some("mal"));
    }

    #[test]
    fn old_clips_come_from_git_and_leave_no_trace() {
        let t = tempfile::tempdir().unwrap();
        let git = |a: &[&str]| cmd::write(t.path(), a).unwrap();
        git(&["init", "-q"]);
        std::fs::write(t.path().join("a.mp3"), b"no es audio de verdad, solo bytes").unwrap();
        git(&["add", "."]);
        git(&["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "x"]);
        let c = clip(Source::Git(t.path().to_owned(), "HEAD:a.mp3".into())).unwrap().ok().unwrap();
        let path = c.path.clone();
        assert_eq!((c.bytes, path.exists()), (33, true));
        let kept = keep(&c);
        drop(c);
        assert!(!path.exists() && kept.exists());
        clean();
        assert!(!kept.exists());
        assert!(clip(Source::Git(t.path().to_owned(), "HEAD:falta.mp3".into())).is_none());
    }

    #[test]
    fn stays_inside_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        DynamicImage::new_rgba8(2, 2).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::fs::create_dir(t.path().join("r")).unwrap();
        std::fs::write(t.path().join("fuera.png"), &png).unwrap();
        std::fs::write(t.path().join("r/a.png"), &png).unwrap();
        let r = t.path().join("r");
        assert!(inside(&r, "a.png").is_some());
        assert!(inside(&r, "../fuera.png").is_none());
        assert!(inside(&r, t.path().join("fuera.png").to_str().unwrap()).is_none());
    }
}
