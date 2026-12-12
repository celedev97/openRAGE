//! Red Dead Redemption 2 particle files (`.ypt`): show, export and apply edits to loose files.

use crate::*;
use rage_formats::ypt_edit::Ypt;
use rage_formats::ypt_model;
use rage_formats::ypt_script::{export, run_line};

fn load(path: &Path) -> Result<(Vec<u8>, rage_resource::Resource)> {
    let data = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let res = rage_rpf::rpf8::parse_resource_file(&data)
        .context("not an RDR2 resource file (RSC8, uncompressed or Oodle)")?;
    Ok((data, res))
}

pub(crate) fn cmd_ypt(cmd: &YptCommand) -> Result<()> {
    match cmd {
        YptCommand::Show { file } => {
            let (_, res) = load(file)?;
            let m = ypt_model::parse(&res)?;
            println!(
                "{}: {} effects, {} emitters, {} particle rules",
                m.name,
                m.effects.len(),
                m.emitters.len(),
                m.particles.len()
            );
            for e in &m.effects {
                println!("effect {}", e.name);
                for ev in &e.events {
                    let em = ev.emitter.map(|i| m.emitters[i].name.as_str()).unwrap_or("?");
                    let pa = ev.particle.map(|i| m.particles[i].name.as_str()).unwrap_or("?");
                    println!("  event: emitter {em} / particle {pa}");
                }
            }
            Ok(())
        }
        YptCommand::Export { file } => {
            let (_, res) = load(file)?;
            print!("{}", export(&ypt_model::parse(&res)?));
            Ok(())
        }
        YptCommand::Apply { file, out, script, op, no_oodle } => {
            let (data, res) = load(file)?;
            let mut y = Ypt::new(&res)?;
            let mut lines: Vec<String> = Vec::new();
            if let Some(s) = script {
                lines.extend(std::fs::read_to_string(s)?.lines().map(str::to_owned));
            }
            lines.extend(op.iter().cloned());
            for line in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                let report = run_line(&mut y, line).map_err(|e| anyhow::anyhow!("{line}: {e}"))?;
                println!("{line}: {report}");
            }
            let raw = rage_rpf::rpf8::resource_file_with_pages(&data, &y.to_resource())
                .context("cannot write the resource")?;
            let file_out = if *no_oodle {
                raw
            } else {
                rage_rpf::rpf8::oodle_stored_resource_file(&raw).context("cannot pack the resource")?
            };
            std::fs::write(out, &file_out)?;
            println!("wrote {} ({} bytes)", out.display(), file_out.len());
            Ok(())
        }
    }
}
