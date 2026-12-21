//! Reading and converting single files: models, maps, animations, audio, metadata, scripts, text.

use crate::*;

mod map;

pub(crate) use map::*;

/// What `openrage model` writes besides the listing.
pub(crate) struct ModelOutput<'a> {
    pub(crate) export: Option<&'a Path>,
    pub(crate) render: Option<&'a Path>,
    pub(crate) yaw: f32,
    pub(crate) anim: Option<&'a str>,
}

pub(crate) fn cmd_model(
    game_dir: &Path,
    path: &str,
    outfit: Option<usize>,
    output: ModelOutput,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let ModelOutput { export, render, yaw, anim } = output;
    let model = match outfit {
        Some(n) => {
            let name = path.rsplit('/').next().unwrap_or(path);
            let stem = name.split('.').next().unwrap_or(name);
            openrage_app::models::load_rdr2_ped(game_dir, stem, n)?
        }
        None => openrage_app::models::load(game_dir, keys.clone(), path)?,
    };
    print_model(&model);
    let stem = path.rsplit('/').next().unwrap_or(path).split('.').next().unwrap_or("model");
    if let Some(out) = export {
        let look = model.default_look();
        let glb = openrage_app::models::to_glb(&model, stem, &look).context("model has nothing to export")?;
        fs::write(out, &glb).with_context(|| format!("writing {}", out.display()))?;
        outln!("Wrote {} ({})", out.display(), human(glb.len() as u64));
        for (reason, n) in model.rigid_meshes(&look) {
            let meshes = if n == 1 { "mesh" } else { "meshes" };
            outln!("  note: {n} {meshes} with skin weights exported rigid: {}", reason.describe());
        }
    }
    if let Some(out) = render {
        render_model(game_dir, keys, &model, out, (yaw, anim))?;
    }
    Ok(())
}

fn print_model(model: &openrage_app::models::LoadedModel) {
    if let Some(p) = &model.ped {
        outln!("{}: outfit {} of {}", p.name, p.outfit, p.outfits);
    }
    if let Some(s) = &model.skeleton {
        outln!("skeleton: {} bones", s.bones.len());
    }
    for index in 0..model.drawables.len() {
        print_model_drawable(model, index);
    }
    for (name, dict) in &model.external {
        outln!("textures from {name}: {}", dict.textures.len());
    }
    let shown = model.parts.iter().filter(|p| p.visible).count();
    outln!("{} parts ({shown} shown):", model.parts.len());
    for p in &model.parts {
        let [x, y, z] = [p.transform[12], p.transform[13], p.transform[14]];
        let mark = if p.visible { "*" } else { " " };
        outln!(
            "  {mark} {:<20} {:<12} at ({x:.2}, {y:.2}, {z:.2})  {}",
            p.name,
            p.group,
            model.drawables[p.drawable].0
        );
    }
    outln!("{} materials:", model.materials.len());
    for m in &model.materials {
        let kind = if m.paint {
            "paint"
        } else if m.textured {
            "textured"
        } else {
            "plain"
        };
        outln!("  {:<24} {kind}", m.label);
    }
}

fn print_model_drawable(model: &openrage_app::models::LoadedModel, index: usize) {
    let (name, d) = &model.drawables[index];
    outln!(
        "{name}: {} meshes, {} vertices, {} triangles, {} shaders",
        d.meshes.len(),
        d.vertex_count(),
        d.triangle_count(),
        d.shaders.len()
    );
    let decoded: usize = d.meshes.iter().map(|mesh| mesh.bone_indices.len().min(mesh.bone_weights.len())).sum();
    match model.export_skeleton(index).map_or(0, |s| s.bones.len()) {
        _ if decoded == 0 => {}
        0 => outln!("  skin weights: {decoded} decoded, none ready for export: the model has no skeleton"),
        bones => {
            let weighted: usize = d
                .meshes
                .iter()
                .filter(|mesh| rage_formats::gltf::has_skin_weights(mesh, bones))
                .map(|mesh| mesh.positions.len())
                .sum();
            outln!("  skin weights: {decoded} decoded, {weighted}/{} vertices ready for export", d.vertex_count());
        }
    }
    for (i, s) in d.shaders.iter().enumerate() {
        let base = s.base_texture().unwrap_or("-");
        let found = if base == "-" || model.texture(d, base).is_some() { "" } else { " (not found)" };
        outln!("  shader {i:>2} {:08x}  base {base}{found}  [{}]", s.name_hash, s.textures.join(", "));
    }
}

/// The pose of `--anim <ycd>:<clip>[@seconds]` for the model's skeleton.
fn anim_skin(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    model: &openrage_app::models::LoadedModel,
    spec: &str,
) -> Result<Vec<rage_formats::math::Mat4>> {
    let (ycd, rest) = spec.rsplit_once(':').context("--anim wants <ycd>:<clip>[@seconds]")?;
    let (clip, secs) = match rest.split_once('@') {
        Some((c, t)) => (c, t.parse::<f32>().context("bad time")?),
        None => (rest, 0.0),
    };
    // A cutscene (.cut) plays its sections joined into one clip per actor.
    let dict = openrage_app::anim::load_clips(game_dir, keys, ycd)?;
    let c = dict.clips.iter().find(|c| c.name.eq_ignore_ascii_case(clip)).context("no such clip")?;
    let (_, part, at) = c.part_at(secs).context("clip without animation")?;
    let a = &dict.animations[part.animation];
    let skel = model.skeleton.as_ref().context("the model has no skeleton")?;
    let binding = openrage_app::anim::Binding::new(skel, a).with_expressions(skel, a, &model.expressions);
    outln!("animating {} of {} bones ({:.1} s clip)", binding.animated_bones(), skel.bones.len(), c.duration());
    Ok(binding.skin(skel, a, a.frame_at(at)))
}

fn render_model(
    game_dir: &Path,
    keys: Option<Arc<GtaVKeys>>,
    model: &openrage_app::models::LoadedModel,
    out: &Path,
    (yaw, anim): (f32, Option<&str>),
) -> Result<()> {
    use openrage_app::render;
    let materials = render::Materials::new(model);
    let view = render::View { yaw: yaw.to_radians(), ..Default::default() };
    let started = Instant::now();
    let look = model.default_look();
    let skin = match anim {
        Some(spec) => Some(anim_skin(game_dir, keys, model, spec)?),
        None => None,
    };
    let (lo, hi) = render::bounds(model, &look.parts).context("nothing to render")?;
    let camera = render::orbit_camera(lo, hi, view);
    let rgba = render::render_camera(model, &look, &materials, &camera, skin.as_deref(), 960, 600);
    let ms = started.elapsed().as_millis();
    fs::write(out, rage_formats::png(960, 600, &rgba)?)?;
    outln!("Rendered {} in {ms} ms", out.display());
    Ok(())
}

pub(crate) fn cmd_clips(game_dir: &Path, path: &str, clip: Option<&str>, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    if openrage_app::anim::is_motion_dictionary(path) {
        let dict = openrage_app::anim::load_motions(game_dir, path)?;
        outln!("{}: {} motions", dict.name, dict.motions.len());
        for m in &dict.motions {
            outln!("  {:<40} {:>6.2}s  {:08x}", m.name, m.duration, m.hash);
        }
        return Ok(());
    }
    let dict = openrage_app::anim::load_clips(game_dir, keys, path)?;
    outln!("{} clips, {} animations", dict.clips.len(), dict.animations.len());
    if openrage_app::detect::game_of(game_dir, &["gta6"]) == Some(openrage_app::batch::Game::Gta6) {
        for model in openrage_app::gta6_models::animation_models(game_dir, path, &dict) {
            outln!("fits {model}");
        }
    }
    for c in &dict.clips {
        let parts: Vec<String> = c
            .parts
            .iter()
            .map(|p| {
                let a = &dict.animations[p.animation];
                format!("anim {} ({} frames, {} tracks)", p.animation, a.frames, a.tracks.len())
            })
            .collect();
        outln!("  {:<40} {:>6.2}s  {}", c.name, c.duration(), parts.join(", "));
    }
    if let Some(name) = clip {
        let c = dict.clips.iter().find(|c| c.name.eq_ignore_ascii_case(name)).context("no such clip")?;
        let a = &dict.animations[c.parts.first().context("clip without animation")?.animation];
        let mut worst_norm = 0f32;
        let mut worst_jump = 0f32;
        for (t, tr) in a.tracks.iter().enumerate() {
            let vals: Vec<[f32; 4]> = (0..a.frames).filter_map(|f| a.value(t, f as f32)).collect();
            if tr.format == 1 {
                for v in &vals {
                    let n = (v.iter().map(|x| x * x).sum::<f32>()).sqrt();
                    worst_norm = worst_norm.max((n - 1.0).abs());
                }
            }
            for w in vals.windows(2) {
                let d = (0..3).map(|i| (w[1][i] - w[0][i]).abs()).fold(0.0, f32::max);
                worst_jump = worst_jump.max(d);
            }
            if t < 12 {
                let first = vals.first().copied().unwrap_or_default();
                let mid = vals.get(vals.len() / 2).copied().unwrap_or_default();
                // GTA VI names bones and tracks by hash.
                let name = if tr.bone_hash != 0 || tr.kind_hash != 0 {
                    let kind = rage_formats::clip6::kind_name(tr.kind_hash);
                    format!(
                        "{:08x} {}",
                        tr.bone_hash,
                        kind.map_or_else(|| format!("{:08x}", tr.kind_hash), str::to_owned)
                    )
                } else {
                    format!("{:04x} track {}", tr.bone, tr.track)
                };
                outln!(
                    "  bone {name} fmt {}: f0 [{:.3} {:.3} {:.3} {:.3}]  mid [{:.3} {:.3} {:.3} {:.3}]",
                    tr.format,
                    first[0],
                    first[1],
                    first[2],
                    first[3],
                    mid[0],
                    mid[1],
                    mid[2],
                    mid[3]
                );
            }
        }
        outln!("worst |q|-1: {worst_norm:.4}, largest frame-to-frame change: {worst_jump:.4}");
    }
    Ok(())
}

pub(crate) fn cmd_audio(game_dir: &Path, path: &str, export: Option<&Path>, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    let awc = openrage_app::audio::load(game_dir, keys, path)?;
    print_awc(&awc);
    if let Some(dir) = export {
        export_awc(&awc, path, dir)?;
    }
    Ok(())
}

/// The bytes of a file in a GTA IV game, and its name.
fn gta4_sound_file(game_dir: &Path, path: &str) -> Result<(Vec<u8>, String)> {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_owned();
    Ok((read_gta4_or_plain_file(game_dir, path, None)?, name))
}

/// Lists a GTA IV sound file's sounds, and writes them as WAV files into `export`.
pub(crate) fn cmd_gta4_sounds(game_dir: &Path, path: &str, export: Option<&Path>) -> Result<()> {
    use rage_formats::ivaud::{self, SoundFile};
    let (data, name) = gta4_sound_file(game_dir, path)?;
    let stream = ivaud::is_stream(&data);
    let write = |file: String, pcm: rage_formats::awc::Pcm| -> Result<()> {
        let Some(dir) = export else { return Ok(()) };
        fs::create_dir_all(dir)?;
        fs::write(dir.join(&file), pcm.to_wav())?;
        outln!("Wrote {} ({:.2}s)", dir.join(&file).display(), pcm.duration_secs());
        Ok(())
    };
    if stream {
        let info = ivaud::info(&data)?;
        let secs = info.samples as f32 / info.sample_rate as f32;
        outln!("{name}: a streamed sound, {} channels, {} Hz, {secs:.1} s", info.channels, info.sample_rate);
        return write(format!("{name}.wav"), ivaud::decode(&data)?);
    }
    let file = SoundFile::parse(&data)?;
    outln!("{name}: a bank of {} sounds", file.sounds.len());
    for s in &file.sounds {
        let looped = s.loop_start.map(|at| format!(", loops from sample {at}")).unwrap_or_default();
        outln!("  {:08x}  {:>8.2}s  {:>6} Hz  {}{looped}", s.hash, s.duration_secs(), s.rate, s.codec_name());
    }
    if export.is_some() {
        for s in &file.sounds {
            match s.decode() {
                Ok(samples) => {
                    let pcm = rage_formats::awc::Pcm { sample_rate: s.rate.into(), channels: 1, samples };
                    write(format!("{name}_{:08x}.wav", s.hash), pcm)?;
                }
                Err(e) => eprintln!("not exported: {e}"),
            }
        }
    }
    Ok(())
}

/// Gives GTA IV's sounds new audio.
pub(crate) fn cmd_gta4_replace_sounds(
    game_dir: &Path,
    path: &str,
    wavs: &[PathBuf],
    save: Option<&Path>,
) -> Result<()> {
    if !(openrage_app::detect::game_of(game_dir, &["gta4"]) == Some(openrage_app::batch::Game::Gta4)) {
        bail!("--replace works for GTA IV's sounds");
    }
    let (data, name) = gta4_sound_file(game_dir, path)?;
    let files = wavs
        .iter()
        .map(|w| {
            let file = w.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            Ok((file, fs::read(w).with_context(|| format!("reading {}", w.display()))?))
        })
        .collect::<Result<Vec<_>>>()?;
    let new = openrage_app::gta4::sounds::replace(&name, &data, &files)?;
    new.changes.iter().for_each(|c| outln!("{c}"));
    new.notes.iter().for_each(|n| outln!("note: {n}"));
    if let Some(out) = save {
        fs::write(out, &new.data)?;
        outln!("Saved {}", out.display());
        return Ok(());
    }
    cmd_edit(game_dir, path, Op::Set(new.data), &format!("New audio for {name}"), None)
}

/// GTA V: gives channels of a multi-channel stream the audio of WAV files (`CHANNEL=FILE.wav`).
pub(crate) fn cmd_replace_stream_channels(
    game_dir: &Path,
    path: &str,
    specs: &[String],
    save: Option<&Path>,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let awc = openrage_app::audio::load(game_dir, keys.clone(), path)?;
    awc.stream_writable()?;
    let mut new = Vec::new();
    for spec in specs {
        let (channel, file) = spec.split_once('=').with_context(|| format!("{spec:?}: use CHANNEL=FILE.wav"))?;
        let channel: usize = channel.trim().parse().with_context(|| format!("{channel:?} is not a channel number"))?;
        let sound = awc.sounds.get(channel).with_context(|| match awc.sounds.len() {
            0 => format!("the stream has no channels, not {channel}"),
            n => format!("the stream has {n} channels (0 to {}), not {channel}", n - 1),
        })?;
        if new.iter().any(|(c, _)| *c == channel) {
            anyhow::bail!("channel {channel} is given twice");
        }
        let wav = fs::read(file).with_context(|| format!("reading {file}"))?;
        let pcm = rage_formats::wav::read_wav(&wav).with_context(|| file.to_owned())?;
        let pcm = if pcm.channels > 1 {
            outln!("{file}: {} channels mixed down to mono", pcm.channels);
            pcm.mixed_to_mono()
        } else {
            pcm
        };
        let pcm = if pcm.sample_rate == sound.sample_rate {
            pcm
        } else {
            outln!("{file}: converted from {} Hz to {} Hz", pcm.sample_rate, sound.sample_rate);
            pcm.resampled(sound.sample_rate)
        };
        outln!("channel {channel}: {} samples ({:.2} s) of {}", pcm.samples.len(), pcm.duration_secs(), sound.samples);
        new.push((channel, pcm.samples));
    }
    let refs: Vec<(usize, &[i16])> = new.iter().map(|(c, s)| (*c, s.as_slice())).collect();
    let data = awc.with_stream_channels_replaced(&refs)?;
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    if let Some(out) = save {
        fs::write(out, &data)?;
        outln!("Saved {}", out.display());
        return Ok(());
    }
    cmd_edit(game_dir, path, Op::Set(data), &format!("New audio for {name}"), keys)
}

/// The container's sounds and the first chunks of its first streams.
fn print_awc(awc: &rage_formats::awc::Awc) {
    outln!("flags {:#06x}, {} streams{}", awc.flags, awc.streams.len(), if awc.encrypted { ", encrypted" } else { "" });
    if let Some(f) = &awc.stream_format {
        outln!(
            "multi-channel stream: {} channels, {} blocks of {}",
            f.channels,
            f.block_count,
            human(f.block_size as u64)
        );
    }
    for s in &awc.sounds {
        outln!(
            "  {:08x}  {:>8.2}s  {:>6} Hz  {}{}",
            s.id,
            s.duration_secs(),
            s.sample_rate,
            s.codec.name(),
            s.channel.map(|c| format!("  channel {c}")).unwrap_or_default()
        );
    }
    for (i, (id, chunks)) in awc.streams.iter().enumerate().take(4) {
        for c in chunks {
            let head = &awc.data[c.offset..(c.offset + 32).min(c.offset + c.size)];
            outln!("  stream {i} {id:08x} chunk {:02x} {:>8} @ {:>8}: {}", c.kind, c.size, c.offset, hex(head));
        }
    }
}

/// Writes the container's sounds (or its one multi-channel stream) as WAV files into `dir`.
fn export_awc(awc: &rage_formats::awc::Awc, path: &str, dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".awc");
    let started = Instant::now();
    if awc.stream_format.is_some() {
        let pcm = awc.decode_stream()?;
        let out = dir.join(format!("{stem}.wav"));
        fs::write(&out, pcm.to_wav())?;
        outln!("Wrote {} ({:.1}s, {} channels)", out.display(), pcm.duration_secs(), pcm.channels);
    } else {
        for (i, s) in awc.sounds.iter().enumerate() {
            let pcm = awc.decode_sound(i)?;
            let out = dir.join(format!("{stem}_{:08x}.wav", s.id));
            fs::write(&out, pcm.to_wav())?;
            outln!("Wrote {} ({:.2}s)", out.display(), pcm.duration_secs());
        }
    }
    outln!("in {} ms", started.elapsed().as_millis());
    Ok(())
}

/// GTA VI: what a texture pool holds, and its textures as PNG.
pub(crate) fn cmd_ttpf(
    path: &Path,
    export: Option<&Path>,
    from: usize,
    count: Option<usize>,
    max_side: Option<u32>,
) -> Result<()> {
    let pool = rage_formats::ttpf::Pool::open(path)?;
    outln!("{}: {} textures", path.display(), pool.len());
    if let Some(dir) = export {
        fs::create_dir_all(dir)?;
    }
    let started = Instant::now();
    let (mut read, mut full) = (0u32, 0u32);
    let mut skipped: std::collections::BTreeMap<String, u32> = Default::default();
    for index in (from..pool.len()).take(count.unwrap_or(usize::MAX)) {
        let d = *pool.descriptor(index).context("texture")?;
        let texture = match pool.texture(index, max_side) {
            Ok(t) => t,
            Err(e) => {
                // By kind: a texture over the limit names the bytes it needs.
                *skipped.entry(e.kind()).or_default() += 1;
                continue;
            }
        };
        read += 1;
        full += u32::from(texture.width == d.width && texture.height == d.height);
        let Some(dir) = export else { continue };
        match texture.to_rgba() {
            Some(rgba) => fs::write(
                dir.join(format!("{index:06}.png")),
                rage_formats::png(texture.width, texture.height, &rgba)?,
            )?,
            None => *skipped.entry(format!("no decoder for format {}", texture.format.name())).or_default() += 1,
        }
    }
    outln!("Read: {read} ({full} at full size) in {} ms", started.elapsed().as_millis());
    for (reason, n) in skipped {
        outln!("Not read: {n} — {reason}");
    }
    Ok(())
}

pub(crate) fn cmd_xml(
    game_dir: &Path,
    path: &str,
    out: Option<&Path>,
    tree: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    // Names of models, textures, … from the search index, so hashes read as names.
    if let Ok(names) = open_index(game_dir).and_then(|i| Ok(i.known_names()?)) {
        rage_formats::names::register(names);
    }
    let xml = openrage_app::metadata::load(game_dir, keys, path)?;
    for e in xml.errors.iter().take(20) {
        eprintln!("warning: {e}");
    }
    if tree {
        fn print(n: &openrage_app::xmltree::Node, depth: usize) {
            outln!("{}{}", "  ".repeat(depth), n.label);
            for (k, v) in &n.fields {
                outln!("{}  · {k}: {v}", "  ".repeat(depth));
            }
            for c in &n.children {
                print(c, depth + 1);
            }
        }
        let started = Instant::now();
        let root = openrage_app::xmltree::parse(&xml.text)?;
        print(&root, 0);
        eprintln!(
            "{} structures, {} of XML, tree built in {} ms",
            root.count(),
            human(xml.text.len() as u64),
            started.elapsed().as_millis()
        );
        return Ok(());
    }
    match out {
        Some(file) => {
            fs::write(file, &xml.text)?;
            outln!(
                "Wrote {} ({}, {}{})",
                file.display(),
                xml.encoding.name(),
                xml.root.as_deref().unwrap_or("?"),
                if xml.errors.is_empty() { String::new() } else { format!(", {} problems", xml.errors.len()) }
            );
        }
        None => outln!("{}", xml.text.trim_end()),
    }
    Ok(())
}

pub(crate) fn cmd_media(
    game_dir: &Path,
    path: &str,
    frames: Option<&Path>,
    every: usize,
    wav: Option<&Path>,
    swf: Option<&Path>,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let data = print_media_rows(game_dir, path, keys)?;
    if let Some(dir) = frames {
        write_bink_frames(&data, dir, every)?;
    }
    if let Some(out) = wav {
        write_bink_sound(&data, path, out)?;
    }
    if let Some(out) = swf {
        fs::write(out, rage_formats::media::gfx_to_swf(&data)?)?;
        outln!("Wrote {}", out.display());
    }
    Ok(())
}

/// Reads the file and prints what is known about it; returns its bytes.
fn print_media_rows(game_dir: &Path, path: &str, keys: Option<Arc<GtaVKeys>>) -> Result<Vec<u8>> {
    let (node, _) = rage_mods::resolve(game_dir, path, keys)?;
    let data = read_media_file(node, path)?;
    for (k, v) in openrage_app::media::rows(&data)? {
        outln!("{k:<14}{v}");
    }
    Ok(data)
}

fn read_media_file(node: Node, path: &str) -> Result<Vec<u8>> {
    match node {
        Node::ArchiveFile(rpf, id) => rpf.read(id).map_err(Into::into),
        Node::PlainFile(p) => fs::read(p).map_err(Into::into),
        Node::Rpf8File(rpf, i) => read_rpf8_entry(&rpf, i),
        Node::Rpf9File(rpf, i) => rpf.read_at(i).map_err(Into::into),
        Node::Gta4File(a, id) => a.read(id).map_err(Into::into),
        _ => bail!("{path} is not a file"),
    }
}

fn read_rpf8_entry(rpf: &rage_rpf::Rpf8, i: usize) -> Result<Vec<u8>> {
    Ok(rpf.read(rpf.entries().and_then(|e| e.get(i)).context("archive table not readable")?)?)
}

fn write_bink_frames(data: &[u8], dir: &Path, every: usize) -> Result<()> {
    let mut player = rage_formats::bink::Player::new(data)?;
    fs::create_dir_all(dir)?;
    let total = player.video.frames();
    for i in 0..total {
        player.advance().with_context(|| format!("frame {i}"))?;
        if i % every.max(1) == 0 {
            let f = player.frame();
            fs::write(dir.join(format!("{i:05}.png")), rage_formats::png(f.width, f.height, &f.rgba())?)?;
        }
    }
    outln!("Wrote {} of {total} frames to {}", total.div_ceil(every.max(1)), dir.display());
    Ok(())
}

fn write_bink_sound(data: &[u8], path: &str, out: &Path) -> Result<()> {
    let video = rage_formats::bink::read(data)?;
    if video.tracks.is_empty() {
        bail!("{path} has no sound");
    }
    for i in 0..video.tracks.len() {
        let Some(pcm) = video.sound(data, i) else { continue };
        let file = if i == 0 { out.to_path_buf() } else { out.with_extension(format!("{}.wav", i + 1)) };
        fs::write(&file, pcm?.to_wav())?;
        outln!("Wrote {}", file.display());
    }
    Ok(())
}

pub(crate) fn cmd_script(
    game_dir: &Path,
    path: &str,
    out: Option<&Path>,
    strings: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let (node, _) = rage_mods::resolve(game_dir, path, keys)?;
    let text = match &node {
        Node::Gta4File(a, id) => sco_text(a, *id, strings)?,
        Node::ArchiveFile(rpf, id) => ysc_text(rpf, *id, strings)?,
        _ => bail!("{path} is not a file inside an archive"),
    };
    write_listing(out, &text)
}

/// Writes a listing to `out`, or prints it.
fn write_listing(out: Option<&Path>, text: &str) -> Result<()> {
    match out {
        Some(file) => {
            fs::write(file, text)?;
            outln!("Wrote {}", file.display());
        }
        None => outln!("{}", text.trim_end()),
    }
    Ok(())
}

/// A GTA IV script as a listing, or its strings.
fn sco_text(a: &rage_rpf::Gta4Archive, id: rage_rpf::Gta4EntryId, strings: bool) -> Result<String> {
    let data = a.read(id)?;
    Ok(if strings {
        openrage_app::gta4::read_sco(&data)?.strings().join("\n") + "\n"
    } else {
        openrage_app::gta4::sco_listing(&a.entry(id).name, &data)?
    })
}

/// A GTA V script as a listing under a header, or its strings.
fn ysc_text(rpf: &Rpf7, id: EntryId, strings: bool) -> Result<String> {
    let s = rage_formats::ysc::parse(&rpf.read_resource(id)?)?;
    Ok(if strings {
        s.all_strings().join("\n") + "\n"
    } else {
        let header = format!(
            "// {}: {} of code, {} natives, {} statics, {} strings, opcode table {}\n",
            s.name,
            human(s.code.len() as u64),
            s.natives.len(),
            s.statics.len(),
            s.all_strings().len(),
            s.table.map_or("unknown (jumps do not line up)".to_owned(), |t| format!("{t:?}"))
        );
        header + &s.listing(openrage_app::natives::name).map_err(|e| anyhow::anyhow!(e))?
    })
}

/// A GTA VI particle dictionary (`.#pt`): its rules by name, and the hashes of what it uses.
fn gta6_particles(rpf: &rage_rpf::Rpf9, i: usize) -> Result<()> {
    let (system, graphics) = openrage_app::rpf9::resource(rpf, i)?;
    let p = rage_formats::pt6::parse(&rage_resource::Resource { version: 0, system, graphics })?;
    outln!(
        "{}: {} effects, {} emitters, {} particle rules, {} models, {} samplers",
        p.name,
        p.effects.len(),
        p.emitters.len(),
        p.particles.len(),
        p.models.len(),
        p.samplers.len()
    );
    for (title, names) in [("effects", &p.effects), ("emitters", &p.emitters), ("particle rules", &p.particles)] {
        outln!("{title}:");
        for name in names {
            outln!("  {name}");
        }
    }
    for e in &p.errors {
        outln!("unreadable: {e}");
    }
    Ok(())
}

pub(crate) fn cmd_particles(game_dir: &Path, path: &str, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    if path.to_ascii_lowercase().ends_with(".wpfl") {
        return gta4_particles(game_dir, path);
    }
    let (node, _) = rage_mods::resolve(game_dir, path, keys)?;
    if let Node::Rpf9File(rpf, i) = &node {
        return gta6_particles(rpf, *i);
    }
    let Node::ArchiveFile(rpf, id) = node else { bail!("{path} is not a file inside an archive") };
    let p = rage_formats::ypt::parse(&rpf.read_resource(id)?)?;
    outln!(
        "{}: {} effects, {} emitters, {} particle rules",
        p.name,
        p.effects.len(),
        p.emitters.len(),
        p.particles.len()
    );
    match &p.textures {
        Some(t) => outln!("{} textures", t.textures.len()),
        None => outln!("no textures"),
    }
    let tris: usize = p.drawables.iter().map(|(_, d)| d.triangle_count()).sum();
    outln!("{} models ({tris} triangles)", p.drawables.len());
    for e in &p.errors {
        outln!("problem: {e}");
    }
    for e in &p.effects {
        outln!("  effect  {e}");
    }
    Ok(())
}

/// Shows a GTA IV effect list (`.wpfl`): effects with their emitters and
/// particle rules, textures.
fn gta4_particles(game_dir: &Path, path: &str) -> Result<()> {
    let data = read_gta4_or_plain_file(game_dir, path, None)?;
    let list = rage_formats::wpfl::parse(&rage_resource::Resource::from_rsc5(&data)?)?;
    print_wpfl_summary(&list);
    for fx in &list.effects {
        outln!("  effect  {} ({:.2}s)", fx.name, fx.duration(&list));
        for ev in &fx.events {
            print_wpfl_event(&list, ev);
        }
    }
    Ok(())
}

/// A file in a GTA IV archive, or on disk.
fn read_gta4_or_plain_file(game_dir: &Path, path: &str, keys: Option<Arc<GtaVKeys>>) -> Result<Vec<u8>> {
    Ok(match rage_mods::resolve(game_dir, path, keys)?.0 {
        Node::Gta4File(a, id) => a.read(id)?,
        Node::PlainFile(p) => fs::read(p)?,
        _ => bail!("{path} is not a file"),
    })
}

/// What an effect list holds, and its problems.
fn print_wpfl_summary(list: &rage_formats::wpfl::EffectList) {
    use rage_formats::wpfl::ParticleKind;
    let sprites = list.particles.iter().filter(|p| p.kind == ParticleKind::Sprite).count();
    outln!(
        "{} effects, {} emitters, {} particle rules ({sprites} sprites, {} models), {} textures, {} models",
        list.effects.len(),
        list.emitters.len(),
        list.particles.len(),
        list.particles.len() - sprites,
        list.textures.as_ref().map_or(0, |t| t.textures.len()),
        list.models
    );
    if list.other_events > 0 {
        outln!("{} events start other effects (not shown)", list.other_events);
    }
    for e in &list.errors {
        outln!("problem: {e}");
    }
}

/// One event of an effect: its emitter and what it emits.
fn print_wpfl_event(list: &rage_formats::wpfl::EffectList, ev: &rage_formats::wpfl::EffectEvent) {
    use rage_formats::wpfl::ParticleKind;
    let (em, pr) = (&list.emitters[ev.emitter], &list.particles[ev.particle]);
    let what = match pr.kind {
        ParticleKind::Sprite => {
            format!("sprite {}{}", pr.texture.as_deref().unwrap_or("-"), if pr.additive { ", glows" } else { "" })
        }
        ParticleKind::Model => "model".to_owned(),
    };
    let life = em.life.at(0.0);
    outln!(
        "            {}: {:.2}s{}, life {:.2}–{:.2}s, {what}",
        em.name,
        em.duration,
        if em.one_shot { " once" } else { "" },
        life[0],
        life[1]
    );
}

pub(crate) fn cmd_text(game_dir: &Path, path: &str, out: Option<&Path>, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    if let Some(form) = openrage_app::gta4::TextForm::of(path) {
        let data = read_gta4_or_plain_file(game_dir, path, keys)?;
        let (text, count) = form.to_text(Some(game_dir), &data)?;
        return write_or_print(out, &text, count, form.counts());
    }
    text_table(game_dir, path, out, keys)
}

fn text_table(game_dir: &Path, path: &str, out: Option<&Path>, keys: Option<Arc<GtaVKeys>>) -> Result<()> {
    use openrage_app::texttable::{self, Kind};
    let yldb = texttable::is_rdr2_text_table(path)
        && openrage_app::detect::game_of(game_dir, &["rdr2"]) == Some(openrage_app::batch::Game::Rdr2);
    let kind = if yldb { Some(Kind::Yldb) } else { Kind::of(path) };
    let kind = kind.context("not a text table (.gxt2, .nametable, .gxt, .yldb), placement file (.wpl), GTA IV animations (.wad), effects (.wpfl), path nodes (.nod) or navigation meshes (.wnv)")?;
    if let Ok(names) = open_index(game_dir).and_then(|i| Ok(i.known_names()?)) {
        rage_formats::names::register(names);
    }
    let data = if yldb { texttable::rdr2_file(game_dir, path)? } else { read_text_source(game_dir, path, keys)? };
    let (text, count) = texttable::to_text(kind, &data)?;
    write_or_print(out, &text, count, "entries")
}

fn read_text_source(game_dir: &Path, path: &str, keys: Option<Arc<GtaVKeys>>) -> Result<Vec<u8>> {
    let (node, _) = rage_mods::resolve(game_dir, path, keys)?;
    Ok(match node {
        Node::ArchiveFile(rpf, id) => rpf.read(id)?,
        Node::Gta4File(a, id) => a.read(id)?,
        Node::PlainFile(p) => fs::read(p)?,
        _ => bail!("{path} is not a file"),
    })
}

/// Writes the text to `out`, or prints it.
fn write_or_print(out: Option<&Path>, text: &str, count: impl std::fmt::Display, noun: &str) -> Result<()> {
    match out {
        Some(file) => {
            fs::write(file, text)?;
            outln!("Wrote {} ({count} {noun})", file.display());
        }
        None => outln!("{}", text.trim_end()),
    }
    Ok(())
}

/// The bytes of the metadata file at `path` (mods included).
fn read_metadata_file(game_dir: &Path, path: &str, keys: Option<Arc<GtaVKeys>>) -> Result<Vec<u8>> {
    Ok(match rage_mods::resolve(game_dir, path, keys)?.0 {
        Node::ArchiveFile(rpf, id) => rpf.read(id)?,
        Node::PlainFile(p) => fs::read(p)?,
        _ => bail!("{path} is not a GTA V metadata file"),
    })
}

/// Writes a metadata file anew from its edited XML.
pub(crate) fn cmd_import_xml(
    game_dir: &Path,
    path: &str,
    file: &Path,
    out: Option<&Path>,
    mods: bool,
    keys: Option<Arc<GtaVKeys>>,
) -> Result<()> {
    let original = read_metadata_file(game_dir, path, keys.clone())?;
    let xml = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let data = openrage_app::metadata::with_xml(&original, &xml)
        .with_context(|| format!("{} does not fit {path}", file.display()))?;
    if let Some(out) = out {
        fs::write(out, &data).with_context(|| format!("writing {}", out.display()))?;
        outln!("Saved {} ({})", out.display(), human(data.len() as u64));
    }
    if mods {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        cmd_edit(game_dir, path, Op::Set(data), &format!("Imported {name} into {path}"), keys)?;
    }
    Ok(())
}
