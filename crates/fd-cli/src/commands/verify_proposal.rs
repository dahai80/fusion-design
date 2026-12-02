//! Issue #58: component-proposal verification — the write-back direction of
//! the two-way design-system sync surface. An agent (fusion-code) writes a
//! proposal as HTML (or a PenDocument JSON) referencing a design system's
//! tokens; this command parses it into a PenDocument, runs the design lint
//! with the desigma admission profile, and exits gate-style: 0 = pass,
//! 1 = at least one Error-severity violation.

use std::path::PathBuf;

use crate::common::read_file_capped;
use crate::LintProfileArg;

pub async fn run(
    file: PathBuf,
    design_system: Option<String>,
    profile: LintProfileArg,
    ipc_base: Option<PathBuf>,
) -> anyhow::Result<()> {
    let content = read_file_capped(&file)?;
    let doc = if content.trim_start().starts_with('{') {
        // PenDocument JSON passthrough (a design-side export can be verified too).
        serde_json::from_str::<fd_canvas_core::PenDocument>(&content)?
    } else {
        // HTML/TSX-ish proposal from an agent; parsed by the shared HTML leaf crate.
        fd_html_parser::html_to_pen_document(&content, "proposal")?
    };

    let profile_lint: fd_design_lint::LintProfile = profile.into();
    let mut linter = fd_design_lint::Linter::with_profile(profile_lint);
    if let Some(ref ds_id) = design_system {
        let mut reg = fd_design_system::DesignSystemRegistry::new();
        reg.register_builtin();
        match reg.get(ds_id) {
            Some(system) => linter = linter.with_design_system(system.clone()),
            None => {
                tracing::warn!(design_system = %ds_id, "design system not found, verifying without tokens")
            }
        }
    }

    let result = linter.lint(&doc);
    let passed = result.stats.errors == 0;
    let ds_effective = design_system.unwrap_or_default();
    let report = serde_json::json!({
        "doc_id": "fusion-design/proposal-verify",
        "doc_type": "proposal-verify",
        "proposal": file.to_string_lossy(),
        "design_system": ds_effective,
        "profile": profile_lint.name(),
        "passed": passed,
        "result": result,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);

    if let Some(base) = ipc_base {
        let link = fd_ecosystem::EcosystemLink::new(&base);
        let msg = fd_ecosystem::LinkMessage {
            target: fd_ecosystem::EcosystemTarget::FusionCLI,
            action: "proposal-verify-done".into(),
            payload: serde_json::json!({
                "proposal": file.to_string_lossy(),
                "design_system": ds_effective,
                "passed": passed,
            }),
        };
        let path = link.send(&msg)?;
        eprintln!("IPC message sent: {}", path.display());
    }

    if !passed {
        eprintln!("gate: FAILED — proposal rejected by the design lint gate");
        std::process::exit(1);
    }
    eprintln!("gate: PASSED — 0 error violations");
    Ok(())
}
