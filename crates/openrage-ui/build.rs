fn main() {
    if std::env::var_os("CARGO_FEATURE_LIVE").is_some() {
        // SAFETY: nothing else runs in this program yet.
        unsafe { std::env::set_var("SLINT_LIVE_PREVIEW", "1") };
    }
    // Debug builds keep element names and types, which the explorer's UI tests
    // use to find elements (Slint's testing backend); release builds leave them out.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let config = slint_build::CompilerConfiguration::new()
        .with_debug_info(debug)
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations("i18n");
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI must compile");
}
