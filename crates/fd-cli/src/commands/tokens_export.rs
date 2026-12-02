//! Issue #58: design-system token export as typed agent context — the pull
//! direction of the two-way design-system sync surface. Emits machine-readable
//! JSON (name/value token pairs + CSS custom properties), optionally written
//! to a file and/or delivered into the fd-ecosystem IPC dirs.

use std::path::PathBuf;

use crate::ThemeModeArg;

fn merged_tokens(
    system: &fd_design_system::DesignSystem,
    theme: fd_design_system::Theme,
) -> Vec<serde_json::Value> {
    // Same merge rule as the server tokens endpoint: light base, dark overlay
    // on top when Dark is requested.
    let overlay: std::collections::HashMap<&str, &fd_design_system::Token> = system
        .dark_tokens
        .as_ref()
        .filter(|_| theme == fd_design_system::Theme::Dark)
        .map(|d| d.iter().map(|t| (t.name.as_str(), t)).collect())
        .unwrap_or_default();
    system
        .tokens
        .iter()
        .map(|t| {
            let value = overlay
                .get(t.name.as_str())
                .map(|d| d.value.to_css_value())
                .unwrap_or_else(|| t.value.to_css_value());
            serde_json::json!({"name": t.name, "value": value})
        })
        .collect()
}

pub async fn run(
    design_system: String,
    theme: ThemeModeArg,
    out: Option<PathBuf>,
    ipc_base: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut reg = fd_design_system::DesignSystemRegistry::new();
    reg.register_builtin();
    let system = reg.get(&design_system).ok_or_else(|| {
        anyhow::anyhow!(
            "design system '{design_system}' not found, available: {:?}",
            reg.list()
        )
    })?;
    let theme: fd_design_system::Theme = theme.into();
    let tokens = merged_tokens(system, theme);
    let theme_str = match theme {
        fd_design_system::Theme::Dark => "Dark",
        fd_design_system::Theme::Light => "Light",
    };
    let report = serde_json::json!({
        "doc_id": "fusion-design/tokens-export",
        "doc_type": "tokens-export",
        "design_system": system.id,
        "name": system.name,
        "theme": theme_str,
        "token_count": tokens.len(),
        "tokens": tokens,
        "css_vars": system.to_css_custom_properties_for_theme(theme),
    });
    let json = serde_json::to_string_pretty(&report)?;

    match &out {
        Some(path) => {
            std::fs::write(path, &json)?;
            eprintln!("tokens-export written: {}", path.display());
        }
        None => println!("{json}"),
    }

    if let Some(base) = ipc_base {
        let link = fd_ecosystem::EcosystemLink::new(&base);
        let msg = fd_ecosystem::LinkMessage {
            target: fd_ecosystem::EcosystemTarget::FusionCLI,
            action: "design-tokens-export".into(),
            payload: serde_json::json!({
                "design_system": system.id,
                "theme": theme_str,
                "tokens": tokens,
            }),
        };
        let path = link.send(&msg)?;
        eprintln!("IPC message sent: {}", path.display());
    }

    Ok(())
}
