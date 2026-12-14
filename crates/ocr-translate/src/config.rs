use crate::translation::settings::TranslationConfig;
pub type AppConfig = storage::config::AppConfig<TranslationConfig>;
pub fn normalize_loaded_config(config: &mut AppConfig) {
    config.translation_config.inspect_loaded_format();
}
pub fn load_for_mutation(path: &std::path::Path) -> Result<AppConfig, String> {
    let mut config = storage::config::load(path)?;
    normalize_loaded_config(&mut config);
    Ok(config)
}
pub fn save(path: &std::path::Path, config: &AppConfig) -> Result<(), String> {
    storage::config::save(path, config)
}
