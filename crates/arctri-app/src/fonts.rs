//! The terminal faces of Arctri, embedded so that a plain binary draws like the packaged app.
use gpui::{font, App, Font, FontFallbacks};

const FAMILY: &str = "Cascadia Mono";
const FALLBACKS: [&str; 3] = [
    "Symbols Nerd Font Mono",
    "IBM Plex Sans Thai Looped",
    "Thonburi",
];

const FACES: [&[u8]; 11] = [
    include_bytes!("../assets/ui/Roboto-400.ttf"),
    include_bytes!("../assets/ui/Roboto-500.ttf"),
    include_bytes!("../assets/ui/Roboto-700.ttf"),
    include_bytes!("../assets/ui/RobotoMono-400.ttf"),
    include_bytes!("../assets/ui/RobotoMono-500.ttf"),
    include_bytes!("../assets/ui/RobotoMono-600.ttf"),
    include_bytes!("../assets/CascadiaMono-Regular.ttf"),
    include_bytes!("../assets/CascadiaMono-SemiBold.ttf"),
    include_bytes!("../assets/IBMPlexSansThaiLooped-Regular.ttf"),
    include_bytes!("../assets/IBMPlexSansThaiLooped-SemiBold.ttf"),
    include_bytes!("../assets/SymbolsNerdFontMono-Regular.ttf"),
];

pub fn terminal_font() -> Font {
    let mut f = font(FAMILY);
    f.fallbacks = Some(FontFallbacks::from_fonts(
        FALLBACKS.map(String::from).to_vec(),
    ));
    f
}

/// Registered from memory, the SemiBold face is a family of its own, so bold text asks for it by name.
pub fn bold_font() -> Font {
    let mut f = terminal_font();
    f.family = "Cascadia Mono SemiBold".into();
    f.weight = gpui::FontWeight::SEMIBOLD;
    f
}

/// GPUI's `add_fonts` is not enough on macOS: CoreText cannot name such a face in a fallback list, and GPUI skips faces
/// without an "m" (the Thai and symbol faces). Registering them for this process solves both.
#[cfg(target_os = "macos")]
pub fn load(_cx: &App) {
    for face in FACES {
        if !macos::register(face) {
            eprintln!("could not register an embedded font");
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn load(cx: &App) {
    if let Err(e) = cx.text_system().add_fonts(FACES.map(Into::into).to_vec()) {
        eprintln!("could not load the embedded fonts: {e}");
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const u8,
            size: usize,
            release: *const c_void,
        ) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGFontCreateWithDataProvider(provider: *mut c_void) -> *mut c_void;
        fn CGFontRelease(font: *mut c_void);
    }

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        fn CTFontManagerRegisterGraphicsFont(font: *mut c_void, error: *mut c_void) -> bool;
    }

    pub fn register(data: &'static [u8]) -> bool {
        // SAFETY: the bytes are 'static so no release callback is needed; every created object is released once.
        unsafe {
            let provider = CGDataProviderCreateWithData(
                std::ptr::null_mut(),
                data.as_ptr(),
                data.len(),
                std::ptr::null(),
            );
            let font = CGFontCreateWithDataProvider(provider);
            CGDataProviderRelease(provider);
            if font.is_null() {
                return false;
            }
            let ok = CTFontManagerRegisterGraphicsFont(font, std::ptr::null_mut());
            CGFontRelease(font);
            ok
        }
    }
}
