//! Red Dead Redemption 2 particle files (`.ypt`): show, export and apply edits to loose files.

use crate::*;
use rage_formats::ypt_edit::{EditError, KeyEdit, Kind, Ypt};
use rage_formats::ypt_model::{self, Key};

fn load(path: &Path) -> Result<(Vec<u8>, rage_resource::Resource)> {
    let data = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let res = rage_rpf::rpf8::parse_resource_file(&data)
        .context("not an RDR2 resource file (RSC8, uncompressed or Oodle)")?;
    Ok((data, res))
}

fn fmt_keys(keys: &[Key]) -> String {
    keys.iter()
        .map(|k| format!("{}:{}", k.time, k.value.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")))
        .collect::<Vec<_>>()
        .join(";")
}

/// `set` lines for every keyframe list, so that an export can be edited and applied again.
fn export(model: &ypt_model::ParticleModel) -> String {
    let mut out = format!("# {}.ypt: edit the values, then `openrage ypt apply`\n", model.name);
    for e in &model.effects {
        out.push_str(&format!("# effect {}\n", e.name));
        for ev in &e.events {
            let n = |i: Option<usize>, names: &[&str]| i.map(|i| names[i].to_owned()).unwrap_or_else(|| "?".into());
            let em: Vec<&str> = model.emitters.iter().map(|x| x.name.as_str()).collect();
            let pa: Vec<&str> = model.particles.iter().map(|x| x.name.as_str()).collect();
            out.push_str(&format!("#   event: emitter {} / particle {}\n", n(ev.emitter, &em), n(ev.particle, &pa)));
        }
    }
    for em in &model.emitters {
        let mut seen = std::collections::HashMap::new();
        for l in em.keyframes.iter().filter(|l| !l.keys.is_empty()) {
            let i = seen.entry(l.name.clone()).or_insert(0usize);
            out.push_str(&format!("set emitter {} {}#{}={}\n", em.name, l.name, i, fmt_keys(&l.keys)));
            *i += 1;
        }
    }
    for p in &model.particles {
        let mut seen = std::collections::HashMap::new();
        for l in p.behaviours.iter().flat_map(|b| &b.keyframes).filter(|l| !l.keys.is_empty()) {
            let i = seen.entry(l.name.clone()).or_insert(0usize);
            out.push_str(&format!("set particle {} {}#{}={}\n", p.name, l.name, i, fmt_keys(&l.keys)));
            *i += 1;
        }
    }
    out
}

fn kind(word: &str) -> std::result::Result<Kind, EditError> {
    match word {
        "emitter" => Ok(Kind::Emitters),
        "particle" => Ok(Kind::Particles),
        "effect" => Ok(Kind::Effects),
        _ => Err(EditError(format!("'{word}': expected emitter, particle or effect"))),
    }
}

/// Runs one script line on the file. Returns a short report.
fn run_line(y: &mut Ypt, line: &str) -> std::result::Result<String, EditError> {
    let w: Vec<&str> = line.split_whitespace().collect();
    match w.as_slice() {
        ["set", k, rule, spec] => {
            let kind = kind(k)?;
            let off = y.find(kind, rule)?;
            let n = y.edit_keys(kind, off, &KeyEdit::parse(spec)?)?;
            Ok(format!("{n} keys"))
        }
        ["rename", old, new] => {
            let (s, h) = y.rename(old, new)?;
            Ok(format!("{s} strings, {h} hashes"))
        }
        ["asset", new] => y.rename_asset(new).map(|_| "asset renamed".into()),
        ["clone", k @ ("emitter" | "particle"), src, new] => {
            let kind = kind(k)?;
            y.clone_rule(kind, src, new)?;
            Ok("cloned".into())
        }
        // clone effect SRC NEW [EVENT:EMITTER:PARTICLE ...]  (EMITTER or PARTICLE may be `-` to keep it)
        ["clone", "effect", src, new, repoint @ ..] => {
            let mut r = Vec::new();
            for item in repoint {
                let p: Vec<&str> = item.split(':').collect();
                let [i, em, pa] = p.as_slice() else {
                    return Err(EditError(format!("'{item}': expected EVENT:EMITTER:PARTICLE")));
                };
                let name = |s: &str| (s != "-").then(|| s.to_owned());
                r.push((
                    i.parse::<usize>().map_err(|_| EditError(format!("bad event index in '{item}'")))?,
                    name(em),
                    name(pa),
                ));
            }
            y.clone_effect(src, new, &r)?;
            Ok("effect cloned".into())
        }
        ["remove", rule, class] => {
            let off = y.find(Kind::Particles, rule)?;
            y.remove_behaviour(off, class).map(|n| format!("{n} behaviours removed"))
        }
        ["shader", rule, name, values] => {
            let off = y.find(Kind::Particles, rule)?;
            let v: std::result::Result<Vec<f32>, _> = values.split(',').map(str::parse::<f32>).collect();
            y.set_shader_var(off, name, &v.map_err(|_| EditError(format!("bad values '{values}'")))?)
                .map(|_| "set".into())
        }
        ["technique", rule, name] => {
            let off = y.find(Kind::Particles, rule)?;
            y.set_technique(off, name);
            Ok("set".into())
        }
        ["texture", name] => {
            y.register_texture(name).map(|new| if new { "registered" } else { "already known" }.into())
        }
        _ => Err(EditError(format!("cannot understand '{line}'"))),
    }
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
