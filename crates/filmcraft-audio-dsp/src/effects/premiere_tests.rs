//! Behavioural tests of the Premiere audio-effect set: neutral settings are (delayed)
//! identity, output is deterministic, latency is constant and correct, and each effect does
//! what it says on generated signals (tones, noise, impulses), plus a realtime-factor check.

use super::*;
use crate::AudioEffect;
use crate::testutil::*;

const SR: f32 = 48000.0;

fn noise(seed: u64, n: usize, amp: f32) -> Vec<f32> {
    let mut r = Rng::new(seed);
    (0..n).map(|_| r.uniform() * amp).collect()
}

fn fx(id: &str, params: &[(&str, f32)]) -> Box<dyn AudioEffect> {
    let mut e = create_effect(id, SR, 2).unwrap_or_else(|| panic!("no effect {id}"));
    for (p, v) in params {
        assert!(e.set_param(p, *v), "{id}.{p}");
    }
    e.reset();
    e
}

fn run(e: &mut dyn AudioEffect, l: &[f32], r: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut a, mut b) = (l.to_vec(), r.to_vec());
    e.process(&mut [&mut a, &mut b]);
    (a, b)
}

/// Settings under which each effect must pass audio through unchanged (apart from latency).
const NEUTRAL: &[(&str, &[(&str, f32)])] = &[("click_remover", &[("threshold", 100.0)])];

#[test]
fn neutral_settings_are_delayed_identity() {
    let n = 24000;
    let l = noise(1, n, 0.25);
    let r = noise(2, n, 0.25);
    for (id, p) in NEUTRAL {
        let mut e = fx(id, p);
        let lat = e.latency();
        let (a, b) = run(e.as_mut(), &l, &r);
        let mut worst = 0.0f32;
        for i in lat..n {
            worst = worst.max((a[i] - l[i - lat]).abs()).max((b[i] - r[i - lat]).abs());
        }
        assert!(worst < 2e-4, "{id}: neutral output differs by {worst}");
    }
}

#[test]
fn every_effect_is_deterministic_and_latency_is_constant() {
    let n = 12000;
    let l = noise(3, n, 0.5);
    let r = noise(4, n, 0.5);
    for e in effects() {
        let mk = || {
            let mut f = (e.create)(SR, 2);
            for p in e.params {
                let v = match p.unit {
                    crate::Unit::Toggle => 1.0 - p.default,
                    crate::Unit::Choice => p.max,
                    _ => p.min + (p.max - p.min) * 0.61,
                };
                f.set_param(p.id, v);
            }
            f
        };
        let lat0 = (e.create)(SR, 2).latency();
        let mut a = mk();
        let mut b = mk();
        assert_eq!(a.latency(), lat0, "{}: latency depends on parameters", e.id);
        let ya = run(a.as_mut(), &l, &r);
        let yb = run(b.as_mut(), &l, &r);
        assert!(ya.0 == yb.0 && ya.1 == yb.1, "{}: not deterministic", e.id);
    }
}

#[test]
fn latency_is_where_the_impulse_lands() {
    // Effects with latency: an impulse comes out exactly `latency` samples later at neutral
    // settings.
    for (id, p) in NEUTRAL {
        let mut e = fx(id, p);
        let lat = e.latency();
        assert!(lat > 0, "{id}");
        let n = lat + 4000;
        let mut l = vec![0.0f32; n];
        l[100] = 0.5;
        let (a, _) = run(e.as_mut(), &l, &l);
        let peak = a.iter().enumerate().max_by(|x, y| x.1.abs().total_cmp(&y.1.abs())).unwrap().0;
        assert_eq!(peak, 100 + lat, "{id}");
        assert!((a[peak] - 0.5).abs() < 1e-3, "{id}: {}", a[peak]);
    }
}

#[test]
fn click_remover_repairs_clicks() {
    let n = SR as usize * 2;
    let clean: Vec<f32> = sine(440.0, 0.3, SR as f64, n, 0.0).iter().zip(noise(9, n, 0.01)).map(|(a, b)| a + b).collect();
    let mut dirty = clean.clone();
    for k in 0..30 {
        let at = 3000 + k * 3001;
        dirty[at] += 0.6;
        dirty[at + 1] -= 0.4;
    }
    let mut e = fx("click_remover", &[]);
    let lat = e.latency();
    let (y, _) = run(e.as_mut(), &dirty, &dirty);
    let err = |s: &[f32], off: usize| -> f64 { (lat + 2000..n).map(|i| ((s[i] - clean[i - off]) as f64).powi(2)).sum::<f64>().sqrt() };
    let before = err(&dirty[..], 0);
    let after = err(&y, lat);
    assert!(db(after / before) < -20.0, "error {before} → {after}");
}

#[test]
fn realtime_factor_sanity() {
    let secs = 2.0;
    let n = (SR * secs) as usize;
    let l = noise(14, n, 0.3);
    let r = noise(15, n, 0.3);
    let mut slowest = (f64::INFINITY, "");
    for e in effects() {
        let mut f = (e.create)(SR, 2);
        let (mut a, mut b) = (l.clone(), r.clone());
        let t0 = std::time::Instant::now();
        for (ca, cb) in a.chunks_mut(512).zip(b.chunks_mut(512)) {
            f.process(&mut [ca, cb]);
        }
        let dt = t0.elapsed().as_secs_f64().max(1e-9);
        let rtf = secs as f64 / dt;
        if rtf < slowest.0 {
            slowest = (rtf, e.id);
        }
        assert!(rtf > 1.0, "{}: only {rtf:.1}× realtime", e.id);
    }
    eprintln!("slowest effect: {} at {:.0}× realtime", slowest.1, slowest.0);
}
