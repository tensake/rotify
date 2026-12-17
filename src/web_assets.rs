//! Embedded web responses. The compact experiment changes placement only.
//! The ordinary builds retain the original compile-time string literals.

macro_rules! embedded_web {
    ($($field:ident $value:ident => $file:literal),+ $(,)?) => {
        #[cfg(rotify_cold_web)]
        #[repr(C, align(16384))]
        struct AssetPack {
            $($field: [u8; include_bytes!($file).len()],)+
        }

        // SAFETY: this immutable, relocation-free byte aggregate has its own
        // section name. The opt-in compact linker fragment places it outside
        // .text, and the release check must verify its read-only LOAD mapping.
        #[cfg(rotify_cold_web)]
        #[used]
        #[unsafe(link_section = ".rotify.web.assets")]
        static PACK: AssetPack = AssetPack {
            $($field: *include_bytes!($file),)+
        };

        $(
            #[cfg(not(rotify_cold_web))]
            pub(super) const $value: &str = include_str!($file);

            #[cfg(rotify_cold_web)]
            pub(super) const $value: &str = match std::str::from_utf8(&PACK.$field) {
                Ok(value) => value,
                Err(_) => panic!("Invalid UTF-8 embedded in a web asset"),
            };
        )+
    };
}

embedded_web! {
    index INDEX => "../web/index.html",
    ui_css UI_CSS => "../web/ui.css",
    ui_js UI_JS => "../web/ui.js",
    embeds_js EMBEDS_JS => "../web/embeds.js",
    editor_js EDITOR_JS => "../web/editor.js",
    markdown_js MARKDOWN_JS => "../web/vendor/markdown-it.mjs",
}
