//! Minimal composition root for the workspace scaffold.
//!
//! UI, storage, credentials and the DigitalOcean client are wired here in later milestones.

use dropletspv_alerting::AlertEngine;
use dropletspv_domain::AlertConfig;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = AlertConfig::default();
    config.validate()?;

    let engines = config
        .rules()
        .map(|rule| AlertEngine::new(rule.clone()))
        .collect::<Result<Vec<_>, _>>()?;

    let rule_count = engines.len();
    println!("dropletspv-dashboard scaffold ready: {rule_count} alert engines");

    Ok(())
}
