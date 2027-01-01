//! Bande-son du film d'ouverture, calculée au moment de la jouer : aucun fichier audio à transporter.
//! Chaque son est posé sur les repères de l'image (voir `intro`), comme sur un banc de montage.
use std::f32::consts::{PI, TAU};
use windows::{
    Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT},
    core::PCWSTR,
};

const RATE: f32 = 44_100.0;

/// Repères du montage, en secondes.
pub struct Cues {
    /// Changement de l'écran, à chaque année.
    pub cuts: Vec<f32>,
    pub arrival: f32,
    /// L'écran grandit jusqu'à la fenêtre.
    pub zoom: f32,
    /// L'interface est en place.
    pub landed: f32,
    pub end: f32,
}

struct Mix {
    dry: Vec<[f32; 2]>,
    seed: u32,
}
impl Mix {
    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
    /// Ajoute un son : `f` reçoit le temps écoulé et rend une valeur, `pan` va de -1 à gauche à 1 à droite.
    fn add(&mut self, from: f32, long: f32, pan: impl Fn(f32) -> f32, mut f: impl FnMut(f32) -> f32) {
        let first = (from * RATE).max(0.0) as usize;
        for i in first..(((from + long) * RATE) as usize).min(self.dry.len()) {
            let t = i as f32 / RATE - from;
            let (x, a) = (f(t), (pan(t / long).clamp(-1.0, 1.0) + 1.0) * PI / 4.0);
            self.dry[i][0] += x * a.cos();
            self.dry[i][1] += x * a.sin();
        }
    }
    /// Souffle : du bruit filtré dont la hauteur et la force suivent `tone(t) = (fréquence, volume)`.
    fn wind(&mut self, from: f32, long: f32, sharp: f32, pan: impl Fn(f32) -> f32, tone: impl Fn(f32) -> (f32, f32)) {
        let (mut low, mut band) = (0.0f32, 0.0f32);
        let mut seed = Mix { dry: vec![], seed: self.seed.wrapping_mul(31) | 1 };
        self.noise();
        self.add(from, long, pan, |t| {
            let (hz, gain) = tone(t);
            let k = 2.0 * (PI * hz.clamp(20.0, 7000.0) / RATE).sin();
            low += k * band;
            band += k * (seed.noise() - low - sharp * band);
            band * gain * sharp.sqrt()
        });
    }
    fn bell(&mut self, from: f32, hz: f32, gain: f32, decay: f32, pan: f32) {
        self.add(from, decay * 5.0, |_| pan, |t| {
            let soft = (t / 0.012).min(1.0);
            let wave = (TAU * hz * t).sin() + 0.35 * (TAU * hz * 2.003 * t).sin() * (-t * 3.0).exp() + 0.12 * (TAU * hz * 4.21 * t).sin() * (-t * 9.0).exp();
            wave * soft * (-t / decay).exp() * gain
        });
    }
    /// Salle : quatre échos accordés par oreille, puis deux diffuseurs.
    fn room(&mut self, wet: f32) {
        for side in 0..2 {
            let mut out = vec![0.0f32; self.dry.len()];
            for (n, back) in [(1687, 0.84), (1931, 0.83), (2213, 0.82), (2539, 0.8)] {
                let n = n + side * 37;
                let (mut line, mut damp) = (vec![0.0f32; n], 0.0);
                for (i, o) in out.iter_mut().enumerate() {
                    let y = line[i % n];
                    damp += 0.45 * (y - damp);
                    line[i % n] = self.dry[i][side] + damp * back;
                    *o += y * 0.25;
                }
            }
            for n in [347, 113] {
                let mut line = vec![0.0f32; n];
                for (i, o) in out.iter_mut().enumerate() {
                    let (y, x) = (line[i % n], *o);
                    line[i % n] = x + y * 0.6;
                    *o = y - 0.6 * line[i % n];
                }
            }
            self.dry.iter_mut().zip(out).for_each(|(d, o)| d[side] += o * wet);
        }
    }
}

fn compose(c: &Cues) -> Vec<[f32; 2]> {
    let mut m = Mix { dry: vec![[0.0; 2]; (c.end * RATE) as usize], seed: 0x9E37_79B9 };
    let start = c.cuts[0];
    let ride = c.arrival - start;
    // Tout se tait juste avant l'impact : ce vide le rend plus fort.
    let hush = c.arrival - 0.13;
    let gate = move |t: f32| ((hush - t) / 0.05).clamp(0.0, 1.0);
    let run = move |t: f32| ((t - start) / ride).clamp(0.0, 1.0);

    // Nappe grave, qui s'ouvre à mesure que l'on accélère.
    for (i, hz) in [55.0f32, 82.41, 110.0, 164.81, 220.0, 277.18].into_iter().enumerate() {
        let (mut low, mut phase) = (0.0f32, i as f32 * 0.37);
        m.add(0.0, hush + 0.05, move |_| [0.0, -0.3, 0.35, -0.6, 0.6, 0.0][i], move |t| {
            let x = run(t);
            phase = (phase + hz * (1.0 + 0.0025 * (t * 0.9 + i as f32).sin()) / RATE).fract();
            let saw = phase * 2.0 - 1.0;
            low += (saw - low) * (0.012 + 0.16 * x * x);
            low * 0.075 * (t / 0.6).min(1.0) * (0.55 + 0.75 * x) * gate(t) * if i > 3 { x } else { 1.0 }
        });
    }
    // Montée : un souffle et une note glissante qui suivent la vitesse.
    m.wind(start, ride, 0.55, |x| (x * 9.0).sin() * 0.35, move |t| {
        let x = t / ride;
        (180.0 + 5200.0 * x.powf(2.6), 0.2 * x.powf(1.7) * gate(t + start))
    });
    let mut phase = 0.0f32;
    m.add(start, ride, |_| 0.0, move |t| {
        let x = t / ride;
        phase = (phase + 110.0 * 2f32.powf(2.6 * x.powf(1.8)) / RATE).fract();
        ((TAU * phase).sin() + 0.3 * (TAU * 2.0 * phase).sin()) * 0.06 * x * x * gate(t + start)
    });
    // Chaque changement d'écran claque : un souffle très court, un coup sourd et un cran, de plus en plus aigus.
    for (i, at) in c.cuts.iter().enumerate() {
        let (x, side) = (i as f32 / c.cuts.len() as f32, if i % 2 == 0 { 0.55 } else { -0.55 });
        let long = 0.24 - 0.11 * x;
        m.wind(at - long * 0.35, long, 0.6, move |p| side * (1.0 - 2.0 * p), move |t| {
            let p = t / long;
            let swell = if p < 0.35 { (p / 0.35).powi(3) } else { (1.0 - (p - 0.35) / 0.65).powi(2) };
            (900.0 + 2200.0 * x + 1800.0 * p, 0.26 * swell)
        });
        m.add(*at, 0.16, |_| 0.0, move |t| (TAU * (95.0 + 45.0 * x) * t * (1.0 - t)).sin() * (t / 0.002).min(1.0) * (-t * 34.0).exp() * 0.3);
        let hz = 1300.0 + 1500.0 * x;
        m.add(*at, 0.07, |_| side * 0.5, move |t| ((TAU * hz * t).sin() + 0.5 * (TAU * hz * 2.7 * t).sin()) * (-t * 110.0).exp() * 0.1);
    }
    // Arrivée : aspiration, coup grave, éclat et accord qui s'ouvre.
    m.wind(c.arrival - 0.5, 0.47, 0.6, |_| 0.0, |t| (900.0 + 5000.0 * t, 0.16 * (t / 0.47).powi(4)));
    let mut phase = 0.0f32;
    m.add(c.arrival, 1.9, |_| 0.0, move |t| {
        phase += (36.0 + 74.0 * (-t * 9.0).exp()) / RATE;
        ((TAU * phase).sin() * 1.5).tanh() * (t / 0.004).min(1.0) * (-t * 2.3).exp() * 0.62
    });
    m.wind(c.arrival, 1.5, 0.8, |_| 0.0, |t| (4200.0 * (-t * 3.2).exp() + 160.0, 0.5 * (-t * 4.0).exp()));
    for (i, hz) in [220.0f32, 329.63, 440.0, 554.37, 659.25, 987.77].into_iter().enumerate() {
        m.bell(c.arrival + 0.02 + i as f32 * 0.035, hz, 0.075, 0.75, (i as f32 - 2.5) * 0.3);
    }
    // L'écran grandit : l'air s'ouvre, puis se pose.
    let long = c.landed - c.zoom + 0.35;
    m.wind(c.zoom, long, 0.7, |_| 0.0, move |t| {
        let p = t / long;
        (260.0 + 2600.0 * (PI * p).sin().powi(2), 0.22 * (PI * p).sin().powi(2))
    });
    // L'interface se pose : deux notes de verre.
    m.bell(c.landed, 659.25, 0.11, 0.4, -0.15);
    m.bell(c.landed + 0.11, 987.77, 0.1, 0.5, 0.15);

    m.room(0.3);
    let out = (c.end - 0.5) * RATE;
    for (i, s) in m.dry.iter_mut().enumerate() {
        let fade = (1.0 - (i as f32 - out) / (0.5 * RATE)).clamp(0.0, 1.0);
        s.iter_mut().for_each(|x| *x = (*x * 1.15).tanh() * 0.72 * fade);
    }
    m.dry
}

/// Le montage au format WAV.
pub fn render(c: &Cues) -> Vec<u8> {
    let s = compose(c);
    let size = s.len() as u32 * 4;
    let mut v = Vec::with_capacity(size as usize + 44);
    v.extend(b"RIFF");
    v.extend((size + 36).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend([1u16, 2].iter().flat_map(|x| x.to_le_bytes()));
    v.extend([RATE as u32, RATE as u32 * 4].iter().flat_map(|x| x.to_le_bytes()));
    v.extend([4u16, 16].iter().flat_map(|x| x.to_le_bytes()));
    v.extend(b"data");
    v.extend(size.to_le_bytes());
    v.extend(s.iter().flatten().flat_map(|x| ((x * 32_767.0) as i16).to_le_bytes()));
    v
}

/// Son en cours : il s'arrête quand on le lâche, avant que sa mémoire soit rendue.
pub struct Playing(#[allow(dead_code)] Vec<u8>);
pub fn play(wav: Vec<u8>) -> Playing {
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
    Playing(wav)
}
impl Drop for Playing {
    fn drop(&mut self) {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, Default::default());
        }
    }
}
