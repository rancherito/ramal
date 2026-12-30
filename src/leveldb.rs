//! Lector mínimo de LevelDB, de solo lectura, para importar la lista de
//! repositorios de GitHub Desktop (la guarda en IndexedDB).
//!
//! No toma el bloqueo de la base ni escribe: funciona con GitHub Desktop abierto.
//! Todo acceso está acotado, porque la app puede estar escribiendo a la vez.

use std::collections::HashMap;
use std::path::Path;

struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn varint(&mut self) -> Option<usize> {
        let mut r = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            r |= u64::from(b & 127) << shift;
            if b < 128 {
                return usize::try_from(r).ok();
            }
        }
        None
    }
    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.varint()?;
        self.take(n)
    }
}

fn le(b: &[u8]) -> usize {
    b.iter().rev().fold(0, |a, &x| a << 8 | usize::from(x))
}

pub fn unsnappy(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = Rd(b);
    let size = r.varint()?;
    // Un tamaño absurdo es un dato roto, no memoria que reservar.
    if size > 64 << 20 {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    while !r.0.is_empty() {
        let t = usize::from(r.byte()?);
        let (len, back) = match t & 3 {
            0 => {
                let mut n = t >> 2;
                if n >= 60 {
                    n = le(r.take(n - 59)?);
                }
                out.extend_from_slice(r.take(n + 1)?);
                continue;
            }
            1 => ((t >> 2 & 7) + 4, t >> 5 << 8 | usize::from(r.byte()?)),
            2 => ((t >> 2) + 1, le(r.take(2)?)),
            _ => ((t >> 2) + 1, le(r.take(4)?)),
        };
        let from = out.len().checked_sub(back).filter(|_| back > 0)?;
        // Puede solaparse con lo que se va escribiendo: byte a byte.
        for i in 0..len {
            out.push(out[from + i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// Última versión de cada clave: secuencia y valor (`None` si se borró).
type Table = HashMap<Vec<u8>, (u64, Option<Vec<u8>>)>;

fn put(t: &mut Table, key: &[u8], seq: u64, val: Option<&[u8]>) {
    if t.get(key).is_none_or(|e| e.0 <= seq) {
        t.insert(key.to_vec(), (seq, val.map(<[u8]>::to_vec)));
    }
}

fn block(file: &[u8], off: usize, size: usize, mut f: impl FnMut(&[u8], &[u8])) -> Option<()> {
    let end = off.checked_add(size)?;
    let raw = file.get(off..end)?;
    let data = if *file.get(end)? == 1 { unsnappy(raw)? } else { raw.to_vec() };
    let tail = data.len().checked_sub(4)?;
    let restarts = le(&data[tail..]);
    let mut r = Rd(data.get(..tail.checked_sub(restarts.checked_mul(4)?)?)?);
    let mut key = Vec::new();
    while !r.0.is_empty() {
        let (shared, new, val) = (r.varint()?, r.varint()?, r.varint()?);
        if shared > key.len() {
            return None;
        }
        key.truncate(shared);
        key.extend_from_slice(r.take(new)?);
        f(&key, r.take(val)?);
    }
    Some(())
}

fn table(file: &[u8], t: &mut Table) -> Option<()> {
    let mut foot = Rd(file.get(file.len().checked_sub(48)?..)?);
    foot.varint()?;
    foot.varint()?;
    let (off, size) = (foot.varint()?, foot.varint()?);
    let mut blocks = Vec::new();
    block(file, off, size, |_, h| {
        let mut h = Rd(h);
        blocks.extend(h.varint().zip(h.varint()));
    })?;
    for (off, size) in blocks {
        block(file, off, size, |k, v| {
            if let Some((key, tag)) = k.split_at_checked(k.len().saturating_sub(8)).filter(|x| x.1.len() == 8) {
                let tag = le(tag) as u64;
                put(t, key, tag >> 8, (tag & 255 == 1).then_some(v));
            }
        });
    }
    Some(())
}

fn log(file: &[u8], t: &mut Table) -> Option<()> {
    const BLOCK: usize = 32768;
    let mut pos = 0;
    let mut rec: Vec<u8> = Vec::new();
    while pos + 7 <= file.len() {
        let left = BLOCK - pos % BLOCK;
        if left < 7 {
            pos += left;
            continue;
        }
        let (len, kind) = (le(&file[pos + 4..pos + 6]), file[pos + 6]);
        let data = file.get(pos + 7..pos + 7 + len)?;
        pos += 7 + len;
        // 1 completo, 2 primero, 3 intermedio, 4 último.
        match kind {
            1 | 2 => rec = data.to_vec(),
            3 | 4 => rec.extend_from_slice(data),
            _ => continue,
        }
        if matches!(kind, 1 | 4) {
            batch(&rec, t);
        }
    }
    Some(())
}

fn batch(rec: &[u8], t: &mut Table) -> Option<()> {
    let mut r = Rd(rec);
    let seq = le(r.take(8)?) as u64;
    let n = le(r.take(4)?) as u64;
    for i in 0..n {
        let live = r.byte()? == 1;
        let key = r.blob()?;
        let val = if live { Some(r.blob()?) } else { None };
        put(t, key, seq + i, val);
    }
    Some(())
}

/// Valores vigentes de la base. Lo ilegible se omite.
pub fn values(dir: &Path) -> std::io::Result<Vec<Vec<u8>>> {
    let mut t = Table::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or_default();
        // Un archivo puede desaparecer mientras se compacta la base.
        match (ext, std::fs::read(&p)) {
            ("ldb" | "sst", Ok(b)) => _ = table(&b, &mut t),
            ("log", Ok(b)) => _ = log(&b, &mut t),
            _ => {}
        }
    }
    Ok(t.into_values().filter_map(|x| x.1).map(|v| inflate(&v).unwrap_or(v)).collect())
}

/// Chromium comprime algunos valores: versión, marca `FF 11 02` y snappy.
fn inflate(v: &[u8]) -> Option<Vec<u8>> {
    let mut r = Rd(v);
    r.varint()?;
    unsnappy(r.0.strip_prefix(&[0xff, 0x11, 0x02])?)
}

fn find(v: &[u8], name: &str) -> Option<usize> {
    let mut needle = vec![b'"', name.len() as u8];
    needle.extend_from_slice(name.as_bytes());
    v.windows(needle.len()).position(|w| w == needle).map(|p| p + needle.len())
}

pub fn has(v: &[u8], name: &str) -> bool {
    find(v, name).is_some()
}

/// Propiedad de texto de un objeto serializado por V8.
pub fn text(v: &[u8], name: &str) -> Option<String> {
    let mut r = Rd(v.get(find(v, name)?..)?);
    let mut tag = r.byte()?;
    while tag == 0 {
        tag = r.byte()?;
    }
    match tag {
        b'"' => Some(r.blob()?.iter().map(|&b| char::from(b)).collect()),
        b'c' => {
            let b = r.blob()?;
            Some(String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| le(c) as u16).collect::<Vec<_>>()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snappy_literals_and_overlapping_copies() {
        // «ab» y una copia de 6 que se solapa consigo misma.
        assert_eq!(unsnappy(&[8, 1 << 2, b'a', b'b', (6 - 1) << 2 | 2, 2, 0]).unwrap(), b"abababab");
        assert_eq!(unsnappy(&[4, (4 - 1) << 2 | 2, 9, 0]), None, "copia fuera de rango");
        assert_eq!(unsnappy(&[0xff, 0xff, 0xff, 0xff, 0x7f, 0]), None, "tamaño absurdo");
    }

    #[test]
    fn v8_strings() {
        let v = [&b"o\"\x04path\"\x02/a\"\x05alias"[..], &[0, b'c', 4, 0xf1, 0, 0x7a, 0], b"{"].concat();
        assert_eq!(text(&v, "path").as_deref(), Some("/a"));
        assert_eq!(text(&v, "alias").as_deref(), Some("ñz"));
        assert_eq!(text(&v, "otro"), None);
    }

    #[test]
    fn log_keeps_the_latest_version_and_survives_damage() {
        let rec = |seq: u64, body: &[u8], n: u32| {
            let mut d = seq.to_le_bytes().to_vec();
            d.extend(n.to_le_bytes());
            d.extend(body);
            let mut r = vec![0; 4];
            r.extend((d.len() as u16).to_le_bytes());
            r.push(1);
            r.extend(d);
            r
        };
        let mut f = rec(1, b"\x01\x01a\x01x\x01\x01b\x01y", 2);
        f.extend(rec(3, b"\x01\x01a\x01z\x00\x01b", 2));
        let mut t = Table::new();
        log(&f, &mut t);
        assert_eq!(t[&b"a"[..]].1.as_deref(), Some(&b"z"[..]));
        assert_eq!(t[&b"b"[..]].1, None);
        // Cortado en cualquier punto, nunca entra en pánico.
        for n in 0..f.len() {
            log(&f[..n], &mut Table::new());
            table(&f[..n], &mut Table::new());
        }
    }
}
