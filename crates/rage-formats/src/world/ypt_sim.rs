//! A rough picture of a Red Dead Redemption 2 particle effect, for the editor: the particles of every part are
//! simulated on the CPU from the curves of the file (spawn rate, life, speed, acceleration, size, colour) and drawn
//! as soft round puffs from the side. It is an approximation: the game draws textures with its own shaders.

use super::ypt_model::{Key, KeyframeList, ParticleModel};

/// Length of the loop, in seconds, over which the 0..1 time of an emitter's curves runs.
const LOOP: f32 = 3.0;
/// Most particles alive per part.
const CAP: usize = 500;

/// The value of a curve at `t` (0..1), linear between its keys.
pub fn sample(keys: &[Key], t: f32) -> [f32; 4] {
    match keys {
        [] => [0.0; 4],
        [k] => k.value,
        _ => {
            if t <= keys[0].time {
                return keys[0].value;
            }
            for w in keys.windows(2) {
                if t <= w[1].time {
                    let span = (w[1].time - w[0].time).max(1e-6);
                    let f = ((t - w[0].time) / span).clamp(0.0, 1.0);
                    return std::array::from_fn(|i| w[0].value[i] + (w[1].value[i] - w[0].value[i]) * f);
                }
            }
            keys[keys.len() - 1].value
        }
    }
}

fn find<'a>(lists: impl Iterator<Item = &'a KeyframeList>, suffix: &str) -> Vec<Key> {
    lists.filter(|l| l.name.ends_with(suffix)).map(|l| l.keys.clone()).next().unwrap_or_default()
}

struct Part {
    rate: Vec<Key>,
    life: Vec<Key>,
    speed: Vec<Key>,
    accel_min: Vec<Key>,
    accel_max: Vec<Key>,
    size_min: Vec<Key>,
    size_max: Vec<Key>,
    col_min: Vec<Key>,
    col_max: Vec<Key>,
    owed: f32,
    live: Vec<Live>,
}

struct Live {
    pos: [f32; 2],
    vel: [f32; 2],
    acc: [f32; 2],
    age: f32,
    life: f32,
    mix: f32,
    scale: f32,
}

pub struct Sim {
    parts: Vec<Part>,
    time: f32,
    rng: u32,
    /// Pixels per metre.
    pub zoom: f32,
}

impl Sim {
    /// The simulation of every part of effect number `effect`.
    pub fn new(model: &ParticleModel, effect: usize) -> Self {
        let mut parts = Vec::new();
        if let Some(e) = model.effects.get(effect) {
            for ev in &e.events {
                let em = ev.emitter.and_then(|i| model.emitters.get(i));
                let pa = ev.particle.and_then(|i| model.particles.get(i));
                let (Some(em), Some(pa)) = (em, pa) else { continue };
                let b = || pa.behaviours.iter().flat_map(|b| b.keyframes.iter());
                parts.push(Part {
                    rate: find(em.keyframes.iter(), "m_spawnRateOverTimeKFP"),
                    life: find(em.keyframes.iter(), "m_particleLifeKFP"),
                    speed: find(em.keyframes.iter(), "m_speedScalarKFP"),
                    accel_min: find(b(), "ptxu_Acceleration:m_xyzMinKFP"),
                    accel_max: find(b(), "ptxu_Acceleration:m_xyzMaxKFP"),
                    size_min: find(b(), "ptxu_Size:m_whdMinKFP"),
                    size_max: find(b(), "ptxu_Size:m_whdMaxKFP"),
                    col_min: find(b(), "ptxu_Colour:m_rgbaMinKFP"),
                    col_max: find(b(), "ptxu_Colour:m_rgbaMaxKFP"),
                    owed: 0.0,
                    live: Vec::new(),
                });
            }
        }
        let mut sim = Self { parts, time: 0.0, rng: 0x9e37_79b9, zoom: 40.0 };
        sim.fit();
        sim
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Runs a few seconds ahead and picks the zoom that shows what came out.
    fn fit(&mut self) {
        let mut reach = Vec::new();
        for _ in 0..90 {
            self.step(1.0 / 30.0);
            for p in &self.parts {
                reach.extend(p.live.iter().map(|l| (l.pos[0].abs() * 1.2).max(l.pos[1].abs() * 0.9)));
            }
        }
        // What most particles reach, so that a few fast sparks do not shrink the picture.
        reach.sort_by(f32::total_cmp);
        let r = reach.get(reach.len() * 9 / 10).copied().unwrap_or(0.5).max(0.5);
        self.zoom = (150.0 / r).clamp(4.0, 400.0);
        self.reset();
    }

    pub fn reset(&mut self) {
        self.time = 0.0;
        for p in &mut self.parts {
            p.live.clear();
            p.owed = 0.0;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn step(&mut self, dt: f32) {
        self.time += dt;
        let tn = (self.time % LOOP) / LOOP;
        for pi in 0..self.parts.len() {
            let (rate, born) = {
                let p = &self.parts[pi];
                let r = sample(&p.rate, tn);
                let rate = ((r[0] + r[1]) * 0.5).max(0.0);
                (rate, rate * dt)
            };
            let _ = rate;
            self.parts[pi].owed += born;
            while self.parts[pi].owed >= 1.0 && self.parts[pi].live.len() < CAP {
                self.parts[pi].owed -= 1.0;
                let (a, b, c, d) = (self.rand(), self.rand(), self.rand(), self.rand());
                let p = &self.parts[pi];
                let life = sample(&p.life, tn);
                let sp = sample(&p.speed, tn);
                let (am, ax) = (sample(&p.accel_min, 0.0), sample(&p.accel_max, 0.0));
                let speed = sp[0] + (sp[1].max(sp[0]) - sp[0]) * a;
                let ang = (b - 0.5) * 1.2;
                let live = Live {
                    pos: [(c - 0.5) * 0.1, 0.0],
                    vel: [speed * ang.sin(), speed * ang.cos()],
                    acc: [am[0] + (ax[0] - am[0]) * c, am[2] + (ax[2] - am[2]) * d],
                    age: 0.0,
                    life: (life[0] + (life[1].max(life[0]) - life[0]) * d).max(0.05),
                    mix: a,
                    scale: 0.8 + 0.4 * b,
                };
                self.parts[pi].live.push(live);
            }
            for l in &mut self.parts[pi].live {
                l.age += dt;
                l.vel[0] += l.acc[0] * dt;
                l.vel[1] += l.acc[1] * dt;
                l.pos[0] += l.vel[0] * dt;
                l.pos[1] += l.vel[1] * dt;
            }
            self.parts[pi].live.retain(|l| l.age < l.life);
        }
    }

    /// An RGBA picture, `w` x `h`, the effect's origin at the middle of the bottom.
    pub fn render(&self, w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0f32; w * h * 3];
        for y in 0..h {
            let g = 0.10 + 0.10 * (1.0 - y as f32 / h as f32);
            for x in 0..w {
                let o = (y * w + x) * 3;
                px[o] = g * 0.9;
                px[o + 1] = g;
                px[o + 2] = g * 1.15;
            }
        }
        let (ox, oy) = (w as f32 / 2.0, h as f32 * 0.85);
        for p in &self.parts {
            for l in &p.live {
                let t = l.age / l.life;
                let (lo, hi) = (sample(&p.col_min, t), sample(&p.col_max, t));
                let col: [f32; 4] = std::array::from_fn(|i| lo[i] + (hi[i] - lo[i]) * l.mix);
                let (so, sx) = (sample(&p.size_min, t), sample(&p.size_max, t));
                let size = (so[0] + (sx[0] - so[0]) * l.mix).max(0.02) * l.scale;
                let r = (size * 0.5 * self.zoom).clamp(1.5, 140.0);
                let (cx, cy) = (ox + l.pos[0] * self.zoom, oy - l.pos[1] * self.zoom);
                let alpha = col[3].clamp(0.0, 1.0) * 0.6;
                let (x0, x1) =
                    ((cx - r).floor().max(0.0) as usize, ((cx + r).ceil() as usize).min(w.saturating_sub(1)));
                let (y0, y1) =
                    ((cy - r).floor().max(0.0) as usize, ((cy + r).ceil() as usize).min(h.saturating_sub(1)));
                if cx + r < 0.0 || cy + r < 0.0 {
                    continue;
                }
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let d2 = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)) / (r * r);
                        if d2 >= 1.0 {
                            continue;
                        }
                        let a = alpha * (1.0 - d2) * (1.0 - d2);
                        let o = (y * w + x) * 3;
                        for c in 0..3 {
                            px[o + c] += (col[c].clamp(0.0, 1.0) - px[o + c]) * a;
                        }
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(w * h * 4);
        for c in px.chunks(3) {
            out.extend(c.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
            out.push(255);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_is_sampled_between_its_keys() {
        let keys = [Key { time: 0.0, value: [0.0; 4] }, Key { time: 1.0, value: [2.0, 4.0, 0.0, 0.0] }];
        assert_eq!(sample(&keys, 0.5), [1.0, 2.0, 0.0, 0.0]);
        assert_eq!(sample(&keys, 3.0), [2.0, 4.0, 0.0, 0.0]);
        assert_eq!(sample(&[], 0.5), [0.0; 4]);
    }

    #[test]
    fn an_effect_with_no_parts_is_empty_and_draws_a_plain_picture() {
        let model = ParticleModel { name: "x".into(), effects: vec![], emitters: vec![], particles: vec![] };
        let sim = Sim::new(&model, 0);
        assert!(sim.is_empty());
        let img = sim.render(8, 4);
        assert_eq!(img.len(), 8 * 4 * 4);
        assert!(img.chunks(4).all(|p| p[3] == 255));
    }
}
