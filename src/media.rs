//! Imágenes para la vista previa. Se decodifican en segundo plano y se reducen
//! enseguida: solo queda en memoria lo que cabe en pantalla.

use crate::git::cmd;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::io::{Cursor, Read, Write};
use std::path::Path;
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

/// Si este proceso se lanzó solo para decodificar, lo hace y termina.
/// Debe ser lo primero que ejecute cada binario que muestre imágenes.
pub fn serve() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(CHILD) {
        return;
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
    let n: Vec<u32> = head.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let size = [n[2] as usize, n[3] as usize];
    (rgba.len() == size[0] * size[1] * 4)
        .then(|| Ok(Picture { full: (n[0], n[1]), bytes, size, rgba: rgba.to_vec() }))
}

fn too_big(n: u64) -> Option<String> {
    (n > MAX_BYTES).then(|| format!("Pesa {} MB: es demasiado grande para la vista previa", n >> 20))
}

/// Imagen guardada en Git; `spec` es `commit:ruta`.
pub fn from_git(root: &Path, spec: &str, max: u32) -> Side {
    let size: u64 = cmd::read_text(root, &["cat-file", "-s", spec]).ok()?.parse().ok()?;
    if let Some(e) = too_big(size) {
        return Some(Err(e));
    }
    let data = cmd::read(root, &["cat-file", "blob", spec]).ok()?;
    Some(decode_apart(&data, max))
}

/// Imagen en disco. No sigue rutas que salgan del repositorio.
pub fn from_disk(root: &Path, rel: &str, max: u32) -> Side {
    let path = root.join(rel).canonicalize().ok()?;
    if !path.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    let meta = path.metadata().ok().filter(|m| m.is_file())?;
    if let Some(e) = too_big(meta.len()) {
        return Some(Err(e));
    }
    Some(decode_apart(&std::fs::read(path).ok()?, max))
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
    fn stays_inside_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        DynamicImage::new_rgba8(2, 2).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::fs::create_dir(t.path().join("r")).unwrap();
        std::fs::write(t.path().join("fuera.png"), &png).unwrap();
        std::fs::write(t.path().join("r/a.png"), &png).unwrap();
        let r = t.path().join("r");
        assert!(from_disk(&r, "a.png", 9).is_some());
        assert!(from_disk(&r, "../fuera.png", 9).is_none());
        assert!(from_disk(&r, t.path().join("fuera.png").to_str().unwrap(), 9).is_none());
    }
}
