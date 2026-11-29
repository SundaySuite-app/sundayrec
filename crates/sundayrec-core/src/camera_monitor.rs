//! Kameramonitoren: hva forhåndsvisningen viser, hvor ofte, og det FAKTISKE
//! formatet som kameraet leverer og opptaket koder.
//!
//! Alt her er rent (ingen tråder, ingen klokke): `src-tauri/src/camera/preview.rs`
//! eier trådene og mater inn tidspunkter og trykk, slik at bremsen, pacingen og
//! avviksregelen kan testes uten kamera.
//!
//! # Tre ting
//!
//! 1. **[`pace_due`]** — hvilke kamerabilder som blir forhåndsvisning. Et
//!    tidsbudsjett (neste planlagte tidspunkt øker med én periode per bilde, så
//!    snittet er eksakt) som tar bildet NÆRMEST tidspunktet, ikke «første etter
//!    fristen». 30 → 15 fps blir derfor jevnt 66,7 ms, og 25 → 20 fps svinger
//!    ikke mer enn kameraets egen bildetid.
//! 2. **[`PreviewBrake`]** — tilpasset rate. Mål: kameraets egen rate, maks
//!    [`MAX_FPS`], [`MAX_WIDTH`] bred. Opptaket har ALLTID forrang: ved trykk
//!    (kø-fyll, tapte bilder, xrun, eller at forhåndsvisningen selv bruker mer
//!    enn 60 % av bildebudsjettet) går den ned en trapp (30 → 20 → 15 → 10 fps,
//!    1280 → 960 px), og opp igjen først etter [`CALM_UP_NS`] ro (hysterese).
//! 3. **[`CameraFormat`]** — det brukeren kan stole på: bredde × høyde, faktisk
//!    og ønsket rate, kodek, speiling og om kameraet leverte noe annet enn
//!    «Videokvalitet» ba om ([`format_mismatch`]).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::capture::VideoQuality;

/// Høyeste forhåndsvisningsrate, uansett kamera (bilder per sekund).
pub const MAX_FPS: f64 = 30.0;
/// Største bredde på et forhåndsvisningsbilde (piksler).
pub const MAX_WIDTH: u32 = 1280;

/// Bremsetrappa: (høyeste fps, bredde) per trinn. Trinn 0 er målet; hvert
/// trinn videre er mildere mot CPU-en. fps kappes alltid av kameraets egen rate.
pub const BRAKE_LADDER: [(f64, u32); 4] = [(30.0, 1280), (20.0, 1280), (15.0, 960), (10.0, 960)];

/// Hvor lenge det må være rolig (uten trykk, uten trinnbytte) før bremsen slippes ett trinn.
pub const CALM_UP_NS: u64 = 10_000_000_000;
/// Minste tid mellom to trinn NED, så målingene rekker å vise virkningen.
pub const DOWN_COOLDOWN_NS: u64 = 1_500_000_000;
/// Kø-fyll (0..1) i kameraets kø over denne grensen er trykk.
pub const QUEUE_LIMIT: f64 = 0.5;
/// Forhåndsvisningens egen behandlingstid over denne andelen av bildebudsjettet er trykk.
pub const BUSY_LIMIT: f64 = 0.6;
/// Et trinn opp som blir fulgt av trykk innen så lang tid teller som sprett: roen som kreves dobles.
const BOUNCE_NS: u64 = 30_000_000_000;
/// Taket for den doblede roen.
const CALM_UP_MAX_NS: u64 = 80_000_000_000;

/// Forhåndsvisningens mål-rate for et kamera på `camera_fps`: kameraets egen,
/// maks [`MAX_FPS`]. Ukjent eller ugyldig rate gir [`MAX_FPS`].
pub fn target_fps(camera_fps: f64) -> f64 {
    if camera_fps.is_finite() && camera_fps >= 1.0 {
        camera_fps.min(MAX_FPS)
    } else {
        MAX_FPS
    }
}

/// Tid mellom forhåndsvisningsbilder ved `fps`.
pub fn period_ns(fps: f64) -> u64 {
    (1_000_000_000.0 / fps.max(1.0)) as u64
}

// ── Pacing ──────────────────────────────────────────────────────────────────

/// Blir bildet fanget på `t_ns` en forhåndsvisning? `due_ns` er neste
/// planlagte tidspunkt (0 = ingen ennå), `prev_t_ns` fangsttiden til forrige
/// kamerabilde (0 = ukjent). Gir nytt planlagt tidspunkt når det blir det.
///
/// Budsjettet øker med én `period_ns` per bilde (ikke «nå + periode»), så snittet
/// er eksakt ved enhver kamerarate. Bildet velges etter FANGSTTID: det tas når
/// det ligger nærmere tidspunktet enn det neste bildet ville gjort (toleranse =
/// halve bildetiden, aldri mer enn halve perioden). Etter et opphold lenger enn
/// en periode starter planen på nytt fra bildet i stedet for å ta igjen med en byge.
pub fn pace_due(t_ns: u64, due_ns: u64, prev_t_ns: u64, period_ns: u64) -> Option<u64> {
    if due_ns == 0 {
        return Some(t_ns.saturating_add(period_ns));
    }
    let frame_dt = if prev_t_ns != 0 && t_ns > prev_t_ns {
        t_ns - prev_t_ns
    } else {
        0
    };
    let tol = (frame_dt / 2).min(period_ns / 2);
    if t_ns.saturating_add(tol) < due_ns {
        return None;
    }
    let next = due_ns.saturating_add(period_ns);
    Some(if t_ns >= next {
        t_ns.saturating_add(period_ns)
    } else {
        next
    })
}

// ── Bremsen ─────────────────────────────────────────────────────────────────

/// Det forhåndsvisningen måler mellom to vurderinger.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    /// Kameraets kø: fylt andel (0..1). Bare under opptak (ellers tømmer dreneren den).
    pub queue_fill: f64,
    /// Bilder kameraets kø har droppet siden forrige vurdering.
    pub drops: u64,
    /// Opptaket har meldt fra (xrun, tapte bilder).
    pub external: bool,
}

/// Tilpasser forhåndsvisningen til trykket. Ren tilstandsmaskin; tidspunkter
/// kommer utenfra (monotone nanosekunder).
#[derive(Clone, Debug)]
pub struct PreviewBrake {
    camera_fps: f64,
    level: usize,
    last_change_ns: Option<u64>,
    last_pressure_ns: Option<u64>,
    last_up_ns: Option<u64>,
    calm_needed_ns: u64,
    /// Glidende snitt av tiden ett forhåndsvisningsbilde tar å lage (ns).
    work_ema_ns: f64,
}

impl PreviewBrake {
    /// Ny brems for et kamera på `camera_fps`, sluppet (trinn 0).
    pub fn new(camera_fps: f64) -> Self {
        Self {
            camera_fps: target_fps(camera_fps),
            level: 0,
            last_change_ns: None,
            last_pressure_ns: None,
            last_up_ns: None,
            calm_needed_ns: CALM_UP_NS,
            work_ema_ns: 0.0,
        }
    }

    /// (fps, bredde) på `level`, kappet av kameraets rate.
    fn effective(&self, level: usize) -> (f64, u32) {
        let (f, w) = BRAKE_LADDER[level.min(BRAKE_LADDER.len() - 1)];
        (f.min(self.camera_fps), w)
    }

    /// Nåværende trinn (0 = ingen brems).
    pub fn level(&self) -> usize {
        self.level
    }

    /// Nåværende forhåndsvisningsrate.
    pub fn fps(&self) -> f64 {
        self.effective(self.level).0
    }

    /// Nåværende største bredde.
    pub fn width(&self) -> u32 {
        self.effective(self.level).1
    }

    /// Tid mellom bilder nå.
    pub fn period_ns(&self) -> u64 {
        period_ns(self.fps())
    }

    /// Er forhåndsvisningen lavere enn målet (trinn 0)?
    pub fn reduced(&self) -> bool {
        self.effective(self.level) != self.effective(0)
    }

    /// Ett forhåndsvisningsbilde tok `ns` å lage.
    pub fn note_work(&mut self, ns: u64) {
        let ns = ns as f64;
        self.work_ema_ns = if self.work_ema_ns == 0.0 {
            ns
        } else {
            self.work_ema_ns * 0.7 + ns * 0.3
        };
    }

    /// Andel av bildebudsjettet (én periode) forhåndsvisningen bruker (glidende).
    pub fn busy_ratio(&self) -> f64 {
        self.work_ema_ns / self.period_ns().max(1) as f64
    }

    /// Nærmeste trinn fra `from` i retning `down` som faktisk endrer (fps, bredde);
    /// et trinn som ikke gjør noe (kamera på 15 fps: 30 → 20 → 15) hoppes over.
    fn next_distinct(&self, from: usize, down: bool) -> Option<usize> {
        let here = self.effective(from);
        let mut i = from;
        loop {
            i = if down {
                (i + 1 < BRAKE_LADDER.len()).then_some(i + 1)?
            } else {
                i.checked_sub(1)?
            };
            if self.effective(i) != here {
                // Ved opptrapping: ta det ØVERSTE trinnet med samme verdi.
                if !down {
                    let v = self.effective(i);
                    while i > 0 && self.effective(i - 1) == v {
                        i -= 1;
                    }
                }
                return Some(i);
            }
        }
    }

    /// Vurder trykket på tidspunkt `now_ns`. `true` når trinnet byttet (rate eller
    /// bredde er endret og skal publiseres).
    pub fn evaluate(&mut self, now_ns: u64, p: Pressure) -> bool {
        let pressure = p.queue_fill > QUEUE_LIMIT
            || p.drops > 0
            || p.external
            || self.busy_ratio() > BUSY_LIMIT;
        if pressure {
            self.last_pressure_ns = Some(now_ns);
            let cooled = self
                .last_change_ns
                .is_none_or(|t| now_ns.saturating_sub(t) >= DOWN_COOLDOWN_NS);
            if cooled && let Some(next) = self.next_distinct(self.level, true) {
                // Trykk rett etter et trinn opp: slippet var for tidlig.
                if self
                    .last_up_ns
                    .is_some_and(|t| now_ns.saturating_sub(t) < BOUNCE_NS)
                {
                    self.calm_needed_ns = (self.calm_needed_ns * 2).min(CALM_UP_MAX_NS);
                }
                self.step_to(next, now_ns);
                return true;
            }
            return false;
        }
        if self.level == 0 {
            self.calm_needed_ns = CALM_UP_NS;
            return false;
        }
        let since = self
            .last_change_ns
            .into_iter()
            .chain(self.last_pressure_ns)
            .max()
            .map_or(u64::MAX, |t| now_ns.saturating_sub(t));
        if since >= self.calm_needed_ns
            && let Some(next) = self.next_distinct(self.level, false)
        {
            self.last_up_ns = Some(now_ns);
            self.step_to(next, now_ns);
            return true;
        }
        false
    }

    fn step_to(&mut self, level: usize, now_ns: u64) {
        self.level = level;
        self.last_change_ns = Some(now_ns);
        // Budsjettet er et annet nå: målingen av det gamle gjelder ikke.
        self.work_ema_ns = 0.0;
    }
}

// ── Formatet ────────────────────────────────────────────────────────────────

/// Det kameraet FAKTISK leverer og opptaket FAKTISK koder (event
/// `camera://format`, kommando `camera_current_format`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "CameraFormat.ts")]
#[serde(rename_all = "camelCase")]
pub struct CameraFormat {
    /// Leverte bredde (kameraets valgte modus).
    pub width: u32,
    /// Levert høyde.
    pub height: u32,
    /// Kameramodusens egen rate (bilder/s).
    pub fps_actual: f64,
    /// Raten opptaket koder med (konstant utrate).
    pub fps_target: f64,
    /// Kameraets pikselformat: `NV12`, `UYVY`, `YUY2`, `MJPEG` …
    pub pixel_format: String,
    /// Kodeken opptaket bruker (f.eks. `h264_videotoolbox`); `None` før et opptak.
    pub codec: Option<String>,
    /// Speilvendt (`videoFlip`).
    pub flip: bool,
    /// «Videokvalitet» som ble bedt om (`720p30`, `1080p30`, `1080p60`), hvis kjent.
    pub requested_quality: Option<String>,
    /// Kameraet leverte noe annet enn det ble bedt om.
    pub mismatch: bool,
    /// Forhåndsvisningens nåværende rate.
    pub preview_fps: f64,
    /// Forhåndsvisningen er bremset ned fra målet.
    pub preview_reduced: bool,
}

/// Det event og kommando bærer: formatet (`None` = ingen kameraøkt, siden
/// ryddes) med et stigende løpenummer. Event og kommandosvar kan komme i
/// vilkårlig rekkefølge; siden beholder den høyeste `seq` den har sett.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "CameraFormat.ts")]
#[serde(rename_all = "camelCase")]
pub struct CameraFormatUpdate {
    /// Stiger med én for hver endring (også når formatet ryddes).
    #[ts(type = "number")]
    pub seq: u64,
    /// Formatet nå, eller `None` når kameraøkta er borte.
    pub format: Option<CameraFormat>,
}

/// «Videokvalitet»-taggen som svarer til `w`×`h` på `fps_num/fps_den`, om noen.
pub fn quality_tag(w: u32, h: u32, fps_num: u32, fps_den: u32) -> Option<&'static str> {
    let fps = (f64::from(fps_num) / f64::from(fps_den.max(1))).round() as u32;
    [
        VideoQuality::P720_30,
        VideoQuality::P1080_30,
        VideoQuality::P1080_60,
    ]
    .into_iter()
    .find(|q| q.dims() == (w, h) && q.fps() == fps)
    .map(quality_name)
}

fn quality_name(q: VideoQuality) -> &'static str {
    match q {
        VideoQuality::P720_30 => "720p30",
        VideoQuality::P1080_30 => "1080p30",
        VideoQuality::P1080_60 => "1080p60",
    }
}

fn quality_of_tag(tag: &str) -> Option<VideoQuality> {
    [
        VideoQuality::P720_30,
        VideoQuality::P1080_30,
        VideoQuality::P1080_60,
    ]
    .into_iter()
    .find(|q| quality_name(*q) == tag)
}

/// Avviker det leverte fra det som ble bedt om? Størrelsen må være lik
/// `requested`s mål (når kvaliteten er kjent), og kameraets rate kan ikke ligge
/// mer enn 10 % under opptakets rate (en høyere rate er greit: konformeren tar
/// hvert N-te bilde).
pub fn format_mismatch(
    width: u32,
    height: u32,
    fps_actual: f64,
    fps_target: f64,
    requested: Option<&str>,
) -> bool {
    if let Some(q) = requested.and_then(quality_of_tag)
        && q.dims() != (width, height)
    {
        return true;
    }
    fps_actual < fps_target * 0.9
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Velger over `secs` s med kamera på `cam_fps` mot `fps`; returnerer valgte tider.
    fn picks(cam_fps: f64, fps: f64, secs: f64) -> Vec<f64> {
        let (frame, period) = (1e9 / cam_fps, period_ns(fps));
        let (mut due, mut prev, mut out) = (0u64, 0u64, Vec::new());
        let mut k = 0u64;
        while (k as f64) * frame < secs * 1e9 {
            let t = ((k as f64) * frame) as u64 + 1;
            if let Some(next) = pace_due(t, due, prev, period) {
                due = next;
                out.push(t as f64 / 1e6);
            }
            prev = t;
            k += 1;
        }
        out
    }

    fn gaps(p: &[f64]) -> Vec<f64> {
        p.windows(2).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn pacing_is_even_for_30_25_and_60_fps_cameras() {
        for (cam, fps) in [
            (30.0, 15.0),
            (60.0, 30.0),
            (60.0, 20.0),
            (30.0, 20.0),
            (25.0, 20.0),
            (25.0, 15.0),
            (30.0, 10.0),
        ] {
            let p = picks(cam, fps, 30.0);
            let rate = p.len() as f64 / 30.0;
            assert!((rate - fps).abs() < 0.2, "{cam}→{fps}: {rate:.2}/s");
            // Jevnt: hvert mellomrom ligger innen ett kamerabilde fra idealet.
            let (ideal, frame) = (1000.0 / fps, 1000.0 / cam);
            for g in gaps(&p) {
                assert!(
                    (g - ideal).abs() <= frame + 0.5,
                    "{cam}→{fps}: gap {g:.1} ms (ideal {ideal:.1}, frame {frame:.1})"
                );
            }
        }
        // Heltallsforhold gir helt like mellomrom.
        let g = gaps(&picks(30.0, 15.0, 10.0));
        let (lo, hi) = g
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), &x| (l.min(x), h.max(x)));
        assert!(hi - lo < 1.0, "30→15 skal være jevnt: {lo:.2}..{hi:.2}");
    }

    #[test]
    fn pacing_never_exceeds_the_camera_and_restarts_after_a_gap() {
        // Tregere kamera enn målet: hvert bilde.
        assert_eq!(picks(10.0, 30.0, 2.0).len(), 20);
        // Etter 5 s opphold: ett bilde, ikke en byge.
        let p = period_ns(15.0);
        let due = pace_due(1_000_000_000, 0, 0, p).unwrap();
        let after = pace_due(6_000_000_000, due, 5_990_000_000, p).unwrap();
        assert!(pace_due(6_010_000_000, after, 6_000_000_000, p).is_none());
    }

    fn calm() -> Pressure {
        Pressure::default()
    }
    fn hot() -> Pressure {
        Pressure {
            queue_fill: 0.8,
            ..Pressure::default()
        }
    }
    const S: u64 = 1_000_000_000;

    #[test]
    fn target_is_the_cameras_own_rate_capped_at_30() {
        assert_eq!(target_fps(60.0), 30.0);
        assert_eq!(target_fps(25.0), 25.0);
        assert_eq!(target_fps(0.0), 30.0);
        assert_eq!(target_fps(f64::NAN), 30.0);
        let b = PreviewBrake::new(60.0);
        assert_eq!((b.fps(), b.width(), b.reduced()), (30.0, 1280, false));
    }

    #[test]
    fn the_brake_steps_down_the_ladder_and_up_again_only_after_calm() {
        let mut b = PreviewBrake::new(30.0);
        let mut t = 0;
        let mut seen = vec![(b.fps(), b.width())];
        for _ in 0..10 {
            t += 2 * S;
            if b.evaluate(t, hot()) {
                seen.push((b.fps(), b.width()));
            }
        }
        assert_eq!(
            seen,
            vec![(30.0, 1280), (20.0, 1280), (15.0, 960), (10.0, 960)]
        );
        assert!(b.reduced());
        // Rolig, men for kort: ingen endring (hysterese).
        t += 9 * S;
        assert!(!b.evaluate(t, calm()));
        assert_eq!(b.level(), 3);
        // 10 s ro: ett trinn opp om gangen.
        t += 2 * S;
        assert!(b.evaluate(t, calm()));
        assert_eq!(b.level(), 2);
        assert!(!b.evaluate(t + S, calm()), "ett trinn per rolig periode");
        t += 11 * S;
        assert!(b.evaluate(t, calm()));
        t += 11 * S;
        assert!(b.evaluate(t, calm()));
        assert_eq!((b.level(), b.reduced()), (0, false));
    }

    #[test]
    fn pressure_interrupts_calm_and_cooldown_spaces_the_steps() {
        let mut b = PreviewBrake::new(30.0);
        assert!(b.evaluate(S, hot()));
        // Midt i nedkjølingen: trykk, men ikke et nytt trinn.
        assert!(!b.evaluate(S + S / 2, hot()));
        assert_eq!(b.level(), 1);
        // Trykk (tapte bilder) etter nedkjølingen: neste trinn, og roen starter på nytt.
        let t = 8 * S;
        assert!(b.evaluate(t, Pressure { drops: 1, ..calm() }));
        assert_eq!(b.level(), 2);
        assert!(!b.evaluate(t + 9 * S, calm()), "under 10 s siden trykk");
        assert_eq!(b.level(), 2);
        assert!(b.evaluate(t + 11 * S, calm()));
        assert_eq!(b.level(), 1);
    }

    #[test]
    fn xrun_drops_and_a_busy_worker_each_count_as_pressure() {
        for p in [
            Pressure {
                external: true,
                ..calm()
            },
            Pressure { drops: 3, ..calm() },
            Pressure {
                queue_fill: 0.51,
                ..calm()
            },
        ] {
            let mut b = PreviewBrake::new(30.0);
            assert!(b.evaluate(S, p), "{p:?}");
        }
        // Behandlingstid: 40 ms av et 33 ms-budsjett.
        let mut b = PreviewBrake::new(30.0);
        for _ in 0..5 {
            b.note_work(40_000_000);
        }
        assert!(b.busy_ratio() > BUSY_LIMIT);
        assert!(b.evaluate(S, calm()));
        // Målingen nullstilles med nytt budsjett: 25 ms av 50 ms = 50 % er greit.
        for _ in 0..5 {
            b.note_work(25_000_000);
        }
        assert!(b.busy_ratio() <= BUSY_LIMIT);
        assert!(!b.evaluate(5 * S, calm()));
        assert_eq!(b.level(), 1);
    }

    #[test]
    fn steps_that_change_nothing_are_skipped_for_a_slow_camera() {
        // 15 fps-kamera: 30 og 20 er begge 15; første ekte trinn er 960 px.
        let mut b = PreviewBrake::new(15.0);
        assert!(b.evaluate(S, hot()));
        assert_eq!((b.fps(), b.width()), (15.0, 960));
        assert!(b.evaluate(4 * S, hot()));
        assert_eq!((b.fps(), b.width()), (10.0, 960));
        assert!(!b.evaluate(8 * S, hot()), "bunnen");
        // Opp igjen: 10 → (15, 960) → (15, 1280).
        let mut t = 8 * S;
        let mut seen = Vec::new();
        for _ in 0..4 {
            t += 11 * S;
            if b.evaluate(t, calm()) {
                seen.push((b.fps(), b.width()));
            }
        }
        assert_eq!(seen, vec![(15.0, 960), (15.0, 1280)]);
        assert!(!b.reduced());
    }

    #[test]
    fn a_bounce_doubles_the_calm_that_is_asked_for() {
        let mut b = PreviewBrake::new(30.0);
        assert!(b.evaluate(S, hot()));
        assert!(b.evaluate(12 * S, calm()), "opp etter 10 s");
        assert!(b.evaluate(14 * S, hot()), "trykk igjen rett etter");
        // Nå kreves 20 s ro.
        assert!(!b.evaluate(30 * S, calm()));
        assert!(b.evaluate(36 * S, calm()));
    }

    #[test]
    fn mismatch_compares_size_to_the_requested_quality_and_rate_to_the_target() {
        // 1080p30 bedt, 1080p30 levert.
        assert!(!format_mismatch(1920, 1080, 30.0, 30.0, Some("1080p30")));
        // Webkamera som bare gir 720p.
        assert!(format_mismatch(1280, 720, 30.0, 30.0, Some("1080p30")));
        // 1080p60 bedt, 30 fps-modus.
        assert!(format_mismatch(1920, 1080, 30.0, 60.0, Some("1080p60")));
        // Høyere kamerarate enn opptaket er greit.
        assert!(!format_mismatch(1920, 1080, 60.0, 30.0, Some("1080p30")));
        // 29,97 mot 30 er ikke et avvik.
        assert!(!format_mismatch(1920, 1080, 29.97, 30.0, Some("1080p30")));
        // Ukjent kvalitet: bare raten teller.
        assert!(!format_mismatch(640, 480, 30.0, 30.0, None));
        assert!(format_mismatch(640, 480, 15.0, 30.0, None));
    }

    #[test]
    fn quality_tags_round_trip() {
        assert_eq!(quality_tag(1920, 1080, 30, 1), Some("1080p30"));
        assert_eq!(quality_tag(1920, 1080, 60, 1), Some("1080p60"));
        assert_eq!(quality_tag(1280, 720, 30000, 1001), Some("720p30"));
        assert_eq!(quality_tag(640, 480, 30, 1), None);
    }

    #[test]
    fn camera_format_serialises_camel_case() {
        let f = CameraFormat {
            width: 1920,
            height: 1080,
            fps_actual: 30.0,
            fps_target: 30.0,
            pixel_format: "NV12".into(),
            codec: None,
            flip: false,
            requested_quality: Some("1080p30".into()),
            mismatch: false,
            preview_fps: 30.0,
            preview_reduced: false,
        };
        let v = serde_json::to_value(&f).unwrap();
        for k in [
            "width",
            "height",
            "fpsActual",
            "fpsTarget",
            "pixelFormat",
            "codec",
            "flip",
            "requestedQuality",
            "mismatch",
            "previewFps",
            "previewReduced",
        ] {
            assert!(v.get(k).is_some(), "missing {k}");
        }
        assert!(v["codec"].is_null());
        let u = CameraFormatUpdate {
            seq: 7,
            format: None,
        };
        let v = serde_json::to_value(&u).unwrap();
        assert_eq!(v["seq"], 7);
        assert!(v["format"].is_null());
    }
}
