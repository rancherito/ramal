//! Audio y video con lo que ya trae el sistema (AVFoundation en macOS).
//! En los demás sistemas no hay fotograma ni reproductor propio: la interfaz
//! ofrece abrir el archivo en la aplicación predeterminada.

/// Fotograma sin reducir ni comprimir, RGBA.
pub struct Frame {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct Probe {
    pub seconds: Option<f64>,
    pub frame: Option<Frame>,
    /// Medidas del video original.
    pub full: (u32, u32),
}

/// Aquí se puede reproducir audio dentro de la app.
pub const PLAYS: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
pub use mac::{Player, probe, svg};

#[cfg(not(target_os = "macos"))]
pub use other::{Player, probe, svg};

#[cfg(not(target_os = "macos"))]
mod other {
    use super::{Frame, Probe};
    use std::path::Path;

    pub fn probe(_: &Path, _: bool, _: usize) -> Probe {
        Probe::default()
    }

    pub fn svg(_: &[u8], _: usize) -> Option<(Frame, (u32, u32))> {
        None
    }

    pub enum Player {}

    impl Player {
        pub fn open(_: &Path) -> Option<Self> {
            None
        }
        pub fn play(&self) {
            match *self {}
        }
        pub fn pause(&self) {
            match *self {}
        }
        pub fn playing(&self) -> bool {
            match *self {}
        }
        pub fn time(&self) -> f64 {
            match *self {}
        }
        pub fn seek(&self, _: f64) {
            match *self {}
        }
        pub fn seconds(&self) -> f64 {
            match *self {}
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Frame, Probe};
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString, NSURL};
    use std::ffi::c_void;
    use std::path::Path;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CMTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    unsafe impl Encode for CMTime {
        const ENCODING: Encoding = Encoding::Struct("?", &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING]);
    }

    unsafe impl RefEncode for CMTime {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
    }

    #[repr(C)]
    struct CGImage([u8; 0]);

    unsafe impl RefEncode for CGImage {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
    }

    #[repr(C)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[repr(C)]
    struct CGContext([u8; 0]);

    unsafe impl RefEncode for CGContext {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGContext", &[]));
    }

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {
        fn CMTimeGetSeconds(t: CMTime) -> f64;
        fn CMTimeMakeWithSeconds(s: f64, scale: i32) -> CMTime;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageGetWidth(i: *const CGImage) -> usize;
        fn CGImageGetHeight(i: *const CGImage) -> usize;
        fn CGImageRelease(i: *const CGImage);
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(c: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            w: usize,
            h: usize,
            bits: usize,
            row: usize,
            space: *mut c_void,
            info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(c: *mut c_void, r: CGRect, i: *const CGImage);
        fn CGContextRelease(c: *mut c_void);
    }

    fn url(path: &Path) -> Retained<NSURL> {
        let s = NSString::from_str(&path.to_string_lossy());
        unsafe { msg_send![class!(NSURL), fileURLWithPath: &*s] }
    }

    /// Duración y, si es video, un fotograma de cerca del comienzo.
    pub fn probe(path: &Path, video: bool, max: usize) -> Probe {
        autoreleasepool(|_| unsafe {
            let mut out = Probe::default();
            let none: Option<&AnyObject> = None;
            let asset: Option<Retained<AnyObject>> =
                msg_send![class!(AVURLAsset), URLAssetWithURL: &*url(path), options: none];
            let Some(asset) = asset else { return out };
            let length: CMTime = msg_send![&*asset, duration];
            let s = CMTimeGetSeconds(length);
            out.seconds = (s.is_finite() && s > 0.0).then_some(s);
            if !video {
                return out;
            }
            let maker: Option<Retained<AnyObject>> =
                msg_send![class!(AVAssetImageGenerator), assetImageGeneratorWithAsset: &*asset];
            let Some(maker) = maker else { return out };
            let _: () = msg_send![&*maker, setAppliesPreferredTrackTransform: true];
            // El primer cuadro suele ser negro: se toma uno un poco después.
            let at = CMTimeMakeWithSeconds((s * 0.1).clamp(0.0, 3.0), 600);
            let (time, err) = (std::ptr::null_mut::<CMTime>(), std::ptr::null_mut::<*mut AnyObject>());
            let img: *mut CGImage = msg_send![&*maker, copyCGImageAtTime: at, actualTime: time, error: err];
            if !img.is_null() {
                out.full = (CGImageGetWidth(img) as u32, CGImageGetHeight(img) as u32);
                out.frame = draw(img, max);
                CGImageRelease(img);
            }
            out
        })
    }

    unsafe fn draw(img: *const CGImage, max: usize) -> Option<Frame> {
        const PREMULTIPLIED_LAST: u32 = 1;
        unsafe {
            let (w, h) = (CGImageGetWidth(img), CGImageGetHeight(img));
            if w == 0 || h == 0 {
                return None;
            }
            let k = (max as f64 / w.max(h) as f64).min(1.0);
            let size = [((w as f64 * k) as usize).max(1), ((h as f64 * k) as usize).max(1)];
            let mut rgba = vec![0u8; size[0] * size[1] * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                size[0],
                size[1],
                8,
                size[0] * 4,
                space,
                PREMULTIPLIED_LAST,
            );
            CGColorSpaceRelease(space);
            if ctx.is_null() {
                return None;
            }
            CGContextDrawImage(ctx, CGRect { x: 0.0, y: 0.0, w: size[0] as f64, h: size[1] as f64 }, img);
            CGContextRelease(ctx);
            Some(Frame { size, rgba })
        }
    }

    /// Dibuja un SVG con el motor de macOS. No ejecuta scripts.
    /// Devuelve también las medidas que declara el archivo.
    pub fn svg(data: &[u8], max: usize) -> Option<(Frame, (u32, u32))> {
        const PREMULTIPLIED_LAST: u32 = 1;
        autoreleasepool(|_| unsafe {
            let raw: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
            let img: Option<Retained<AnyObject>> = msg_send![raw, initWithData: &*NSData::with_bytes(data)];
            let img = img?;
            let full: NSSize = msg_send![&*img, size];
            let long = full.width.max(full.height);
            if !(full.width >= 1.0 && full.height >= 1.0 && long.is_finite()) {
                return None;
            }
            // Es vectorial: un ícono de 24 px se dibuja grande y nítido.
            let k = (long * 2.0).max(800.0).min(max as f64) / long;
            let size = [((full.width * k) as usize).max(1), ((full.height * k) as usize).max(1)];
            let mut rgba = vec![0u8; size[0] * size[1] * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            let data = rgba.as_mut_ptr().cast();
            let cg = CGBitmapContextCreate(data, size[0], size[1], 8, size[0] * 4, space, PREMULTIPLIED_LAST);
            CGColorSpaceRelease(space);
            if cg.is_null() {
                return None;
            }
            let ctx: Option<Retained<AnyObject>> = msg_send![
                class!(NSGraphicsContext),
                graphicsContextWithCGContext: cg.cast::<CGContext>(),
                flipped: false
            ];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: ctx.as_deref()];
            let r = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size[0] as f64, size[1] as f64));
            let _: () = msg_send![&*img, drawInRect: r];
            let none: Option<&AnyObject> = None;
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: none];
            drop(ctx);
            CGContextRelease(cg);
            // El sistema entrega el color ya multiplicado por la transparencia.
            for px in rgba.as_chunks_mut::<4>().0.iter_mut().filter(|px| px[3] > 0 && px[3] < 255) {
                let a = u32::from(px[3]);
                px[..3].iter_mut().for_each(|c| *c = (u32::from(*c) * 255 / a).min(255) as u8);
            }
            Some((Frame { size, rgba }, (full.width.round() as u32, full.height.round() as u32)))
        })
    }

    /// Reproductor del sistema: lee el archivo por partes, no entero.
    pub struct Player(Retained<AnyObject>);

    impl Player {
        pub fn open(path: &Path) -> Option<Self> {
            unsafe {
                let raw: Allocated<AnyObject> = msg_send![class!(AVAudioPlayer), alloc];
                let err = std::ptr::null_mut::<*mut AnyObject>();
                let p: Option<Retained<AnyObject>> = msg_send![raw, initWithContentsOfURL: &*url(path), error: err];
                p.map(Self)
            }
        }
        pub fn play(&self) {
            let _: bool = unsafe { msg_send![&*self.0, play] };
        }
        pub fn pause(&self) {
            unsafe { msg_send![&*self.0, pause] }
        }
        pub fn playing(&self) -> bool {
            unsafe { msg_send![&*self.0, isPlaying] }
        }
        pub fn time(&self) -> f64 {
            unsafe { msg_send![&*self.0, currentTime] }
        }
        pub fn seek(&self, t: f64) {
            unsafe { msg_send![&*self.0, setCurrentTime: t] }
        }
        pub fn seconds(&self) -> f64 {
            unsafe { msg_send![&*self.0, duration] }
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            unsafe { msg_send![&*self.0, stop] }
        }
    }
}
