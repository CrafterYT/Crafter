//! Compiles the interface. The style only affects scroll bars.

fn main() -> Result<(), slint_build::CompileError> {
    // Tests find buttons by these names. The release build does not carry them.
    let is_debug = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles)
        .with_debug_info(is_debug);
    slint_build::compile_with_config("ui/main.slint", config)
}
