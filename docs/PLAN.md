# Plan — SundayRec etter «rent bord»

_Sist gått gjennom: 2026-12-30, ved gjennomgangen før **v0.39.0** (feilretting og opprydding, se [GJENNOMGANG-2026-12](GJENNOMGANG-2026-12.md)). Før det: v0.38.0 «detaljrunden» (statuslinja sier mindre når alt er i orden, Varsel og Vekk som panel under flisene, hvitt ikon i menylinja), v0.37.0 «stille lydmodus», v0.36.0 «låst skjerm» og v0.35.0 «én redigeringsflate»._

Én side som svarer på «hva er SundayRec nå, hva er bevisst fjernet, og hva er ikke
gjort?». Et punkt som ikke står her, er ikke planlagt. Kartet over alle
dokumentene er [`docs/README.md`](README.md).

## Hva SundayRec er nå

Kjernen i fem linjer:

1. **Ta opp** gudstjenesten — én stor knapp, krasjtrygg lydfangst rett til WAV, valgfritt kamera (bildet fyller flaten). Mens det tas opp viser skjermen bare opptaket, og det stoppes ved å holde den røde knappen i ett sekund.
2. **Planlegg** faste opptak i ukestripa nederst på Ta opp; maskinen vekkes, tar opp og stopper uten at noen trykker (med «+30» og «∞» på et planlagt stopp).
3. **Rediger** opptaket: bølgeform med klipp (dra, «Klipp», angre), forslag om stillhet som du godtar eller avviser, bildet for videoopptak, og «Podkastklar lyd» (−16 LUFS) som én bryter.
4. **Eksporter** fila, med intro og outro om du vil — appen laster ikke opp noe sted; fila på disk er overleveringen.
5. **Si fra** på maskinen når et opptak feiler eller blir stille — ingen e-post, ingen sky.

## To flater og et tannhjul («én flate», v0.32.0-beta.1)

| Flate            | Hva                                                                                                                                                                                                                                                                |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Ta opp**       | Kilde-brikka med L/R-måler (åpner **lydarket**: enhet, kanalpar, mappe, kvalitet og flisene Før, Stille, Del, Rydd, Maks), den store knappen, kameraet, og **ukestripa** med Auto, Oppstart, Vekk og Varsel.                                                       |
| **Opptaksmodus** | Bare opptaket: klokke, måler, «Hold» for å stoppe, stopplinja («Stopper 12:30» + «+30» + «∞», eller «Til du stopper»). Skjermleser får en bekreftelsesdialog i stedet for holdet.                                                                                  |
| **Opptak**       | Lista med mini-bølgeform; et klikk åpner redigeringen på samme side (bilde, klipp, stillhetsforslag). **Eksportarket** er et sideark: formatkort (MP3 «Podkast», WAV «Arkiv», MP4 «Video»), Podkast-, Intro- og Outro-flis. Papirkurven er et ikon oppe til høyre. |
| **Tannhjulet**   | Et kort over siden du kom fra: Språk (norsk/engelsk), Oppdatering (kanal, automatisk), Anonym statistikk, Om (logg, lisenser).                                                                                                                                     |

Første gang er tre hintbobler oppå Ta opp: lydkilde (med lydport), mappe, faste opptak. Gamle lenker (`?goto=plan`, `settings:sound` …) lander på riktig flate; oversettelsen står øverst i [SMOKE-TEST.md](SMOKE-TEST.md).

## Bevisst fjernet i gjennomgangen 2026-12

- **Ubrukt kode:** delene av lydbiblioteket appen ikke bruker, skjermkomponenter og funksjoner uten kaller, og restene av de seks kommandoene under. `npm run unused-exports` stopper nye i skjermdelen.

## Bevisst fjernet i «én flate» — legg det ikke inn igjen uten en eierbeslutning

- **Plan-siden:** ukevisningen bor i stripa på Ta opp; en egen side for den er borte.
- **Innstillinger som side:** Lyd og kanaler, Kamera, Lagringsmappe og format, Varsler og Opptaksvalg er flyttet dit de brukes (lydarket, kameraknappen, stripa). Tannhjulet har bare fire rader.
- **FLAC som valg i eksportarket:** formatkortene er MP3 «Podkast», WAV «Arkiv» og MP4 «Video». Motoren kan fortsatt FLAC; ingen av eierens formater er det.
- **Stopp-dialogen «Stoppe opptaket?»** som standard: erstattet av «Hold» (ett sekund). Dialogen finnes bare igjen som veien for VoiceOver/Narrator, som ikke kan holde en knapp.
- **«+ 15 min» / «Avbryt» på planlagt stopp:** erstattet av «+30» og «∞».
- **Første-gang-veiviseren som sider:** erstattet av tre hint. Språk følger maskinen og velges i tannhjulet.
- **Eksportsiden og eksportdialogen:** eksporten er et sideark i redigeringen (var allerede borte som side siden «rent bord»).

## Bevisst fjernet i «rent bord» — legg det ikke inn igjen uten en eierbeslutning

- **Læring:** ingen læring av rettelser, ingen prekensøk (D1/earshot og den nevrale VAD-en er avlyst), ingen forslag om hvor prekenen er.
- **Tillegg:** Diagnose med testopptak og målebenk, «Legg ut», kirkeprofil og kirkekalender, spesialopptak (se [«Flere valg per planlagt opptak»](#eierbeslutning-flere-valg-per-planlagt-opptak-2026-11): én tid kan nå avvike fra standard, men et eget spesialopptak-skjema kommer ikke tilbake), eksport/import av innstillingsprofil, overføring fra Electron-appen, haptikk, bannerboksen om e-postvarsler.
- **Mastering:** bare én lydoppskrift — «Podkastklar lyd». Borte: «Tale og musikk», den avanserte mikseren, kanalreparasjon som valg.
- **Språk:** bare norsk og engelsk. Svensk, dansk, tysk, fransk og polsk er fjernet (lagrede verdier leses og ignoreres).
- **Sider:** kontrollrommet på Ta opp, Eksportsiden, «Sist redigert»-kortet, Avansert som egen flate, Sjekk maskinen i menylinja, sjekklisten «Klar til søndag», språk-/kvalitets-/varselsteg i første gang.
- **Kommandoer og kode:** seks kommandoer uten kaller (`editor_master_cancel`, `recording_update_note`, `scheduler_check_missed`, `telemetry_count`, `telemetry_queue_status`, `wake_get_sleep_config`), pausemekanismen for språk, `DecisionCard`.
- **Før dette igjen:** direkte strømming, sky/podkast-RSS/kanalhåndtrykk, whisper og AI-følgesvenn, e-postvarsler (fjernet i v0.14–R2).

## Eierbeslutning: «Flere valg» per planlagt opptak (2026-11)

Eieren ba uttrykkelig om at en tid i planen kan avvike fra standard. Det **overstyrer**
«ingen spesialopptak» fra «rent bord» for nøyaktig dette, og ikke mer:

- **Hva en tid kan ha av egne valg** (`SlotOptions`, alt valgfritt, `None` = «som vanlig»):
  navn, video på/av med eget kamera, videokvalitet (720p30 / 1080p30 / 1080p60),
  lydkvalitet (God / Best / Arkiv), egen lydkilde, stopp ved stillhet, del opp og
  før-opptak. I tillegg gjentakelse: hver uke (som før), **bare én dato** (`date`) eller
  **hopp over en dato** (`skipDates`, for høytider).
- **Hvordan:** valgene legges over innstillingene i Rust (`Settings::with_slot_options`) når
  en planlagt tid starter, sjekkes (utstyr, kamera) og forklares i planhelsen. De leses fra
  de lagrede innstillingene og aldri fra rendereren (sikkerhetsregel E1).
  `video_quality` er også en vanlig innstilling (standard 1080p30).
- **Det som ikke kommer tilbake:** et eget spesialopptak-skjema, kirkekalender, import av
  helligdager. Engangs-tider og hoppede datoer legges inn for hånd i «Flere valg».
- **Grenser som er gjort bevisste:** et opptak som allerede går når tiden starter (tatt over
  for hånd) beholder sine egne innstillinger; bare stoppen er tidens. Før-opptak henter
  bare fra bufferen som allerede går (er den av i innstillingene, er det ingenting å hente).
  En forhistorisk engangs-tid og gamle hoppede datoer ryddes bort ved lagring.

Historikken ligger i [`archive/`](archive/): [OMBYGGING](archive/OMBYGGING.md),
[GJENNOMFORING](archive/GJENNOMFORING.md), [LYDMOTOR](archive/LYDMOTOR.md),
[VIDEOMOTOR](archive/VIDEOMOTOR.md), [APP-SHELL](archive/APP-SHELL.md),
[NEEDS-RICHARD](archive/NEEDS-RICHARD.md) og de andre.

## Åpent — rigg trengs

Ingenting av dette kan bevises i den headless gaten. Gå gjennom det på
[`RIG-DAY.md`](RIG-DAY.md) / [`SMOKE-TEST.md`](SMOKE-TEST.md) og før resultatet inn her.

- [ ] **Advarselen om død kanal** i editoren på ekte maskinvare (miksebord med en kanal som er av).
- [ ] **Eksportarket:** fokus går inn i arket og tilbake når det lukkes, i WKWebView (Mac) og WebView2 (Windows).
- [ ] **Intro/outro:** den native fildialogen for jingle (velg, fjern, borte fil ved eksport).
- [ ] **Ukevisningen i ekte Tauri** (ikke bare nettleserharnessen), også med berøring og penn.
- [ ] **Qu-5 / Windows ASIO:** et langt opptak på ekte kort, kanalrekkefølge og at dødkanalvarselet stemmer.
- [ ] **Flere valg per planlagt opptak:** en tid med video og 720p, og en med bare lyd. Filene skal stemme med valgene (mp4 med bilde og 1280×720 mot lydfil), navnet står i filnavnet, og en tid med egen lydkilde tar opp fra den kilden. En «hopp over»-dato skal ikke starte, og en «bare denne datoen»-tid skal starte én gang og aldri igjen. Prøv også 1080p60 på kameraet som skal brukes: et kamera som ikke leverer 60 bilder gir like fullt jevn 60 (bildene gjentas).
- [ ] **Planlagt start/stopp og vekking:** en tid noen minutter fram starter og stopper av seg selv, også fra hvilemodus (Mac: admin-ledetekst én gang; Windows: vekketimere).
- [ ] **Første gang på en fersk maskin:** alle tre hintene, inkludert lydporten med ekte lyd og mappedialogen, og at Tab når hintboblen mens lydarket står åpent.
- [ ] **Kamerabildet på svak Windows-PC (v0.34.0):** forhåndsvisningen sikter på kameraets egen rate, høyst 30 bilder i sekundet og 1280 px, også under opptak, og bremser selv (30→20→15→10, 1280→960) når kamerakøen fylles, bilder droppes, lyden får xrun eller forhåndsvisningen bruker over 60 % av tiden. Mål CPU med kamera på, før og under et opptak, se at ingen bilder hoppes over i opptaket, og at bremsen slipper igjen etter ro. Tersklene (50 % kø, 60 % travel, 10 s ro) står i `crates/sundayrec-core/src/camera_monitor.rs` og er ikke stemt på ekte maskin.
- [ ] **Formatchipen og hele bildet (v0.34.0):** chipen («1920×1080 · 16:9 · 30 fps») skal stemme med `ffprobe` på filen; et kamera som ikke gir valgt kvalitet gir gul chip. Prøv et eksternt USB/MJPEG-kamera og et 4:3-kamera: hele bildet synlig, ingen beskjæring, klokke og målere utenfor bildet når det er plass, også i WebView2.
- [ ] **H.264-avspilling i redigeringen:** et videoopptak spilles i `<video>` i WKWebView (Mac) og WebView2 (Windows); spill, søk og pause følger spillehodet, og bildet står i takt med lyden etter klipp.
- [ ] **Hold-for-stopp med VoiceOver og Narrator:** knappen leses opp som «Hold inne for å stoppe», et klikk fra skjermleseren åpner bekreftelsen, Escape lar opptaket gå; og med tastatur holder Mellomrom/Enter i ett sekund.
- [ ] **Planlagt opptak med «+30» og «∞» på ekte utstyr:** en tid noen minutter fram; «+30» flytter slutten, «∞» gjør at det aldri stopper av seg selv, og Tab i opptaksmodus går bare mellom Hold, +30 og ∞.
- [ ] **v0.35 Auto-nivå på ekte lydkort:** dra «Juster»-glideren mens det spiller og lytt etter at gevinsten glir uten klikk (~10 ms rampe); og at «Etter» krysstoner fra tørr til behandlet lyd når kjeden er klar («Gjør klar lyd … NN %» forsvinner). Bytt Auto-nivå av/på og «Podkastklar lyd» mens det spiller: ny kjede, og forskyvningen skal ligge riktig etterpå.
- [ ] **v0.35 målingen på en 90 minutter lang fil:** tid og minne for `editor_level_plan` (strømmet, ingen hel-fil-buffer) og for kjeden til «Etter»; opptak og eksport skal gå foran (`level_plan_busy` gir rolig tekst og nytt forsøk).
- [ ] **v0.35 oppsettet i WebView2 (Windows):** én flate på full bredde (data-editor), verktøyraden bryter under ~900 px, og bølgeformen tegner gevinsten med advarselskant.
- [ ] **v0.35 gammel redigeringstilstand fra v0.34:** åpne et opptak med kutt/valg lagret i v0.34 og se at det leses uten feil (ingen Klipp/Lyd-steg, Auto-nivå på som standard).
- [ ] **v0.35 forhåndslyttingen kan klippe hardt:** skyves den live gevinsten forbi begrenseren som er bakt i kjeden, kan lyttingen klippe; eksporten er eksakt (begrenser etter planen). Lytt og sammenlign med en eksportert fil.
- [ ] **v0.36 maksimert oppstart:** Mac og Windows (WebView2, skalering 100/125/150 %) åpner maksimert; med «Åpne maksimert» av åpner 1320×820 midt på skjermen. Planlagt skjult oppstart (`--scheduled`) skal ikke vise vinduet. v0.36.1: vinduet starter skjult og vises først når størrelsen er satt — sjekk at det ikke blinker, og at det faktisk vises (Mac og Windows).
- [ ] **v0.37 lyd ⇄ kamera med ekte kamera:** slå kameraet på og av på Mac (WKWebView) og Windows (WebView2): knappen glir jevnt, bildet vokser fram fra hjørnet og krymper inn igjen uten hakk, og kameraet starter/stopper som før. Med «Reduser bevegelse» på skal byttet være øyeblikkelig.
- [ ] **v0.37 verktøytipsene:** hold musa over Ta opp, kameravalget, «Test planen», vekkeknappene og «Juster»/«Podkastklar» i redigeringen — teksten skal komme, også i WebView2.
- [ ] **v0.36 låst skjerm på 13-tommer og 960×640:** ingen side ruller på Opptak, Bibliotek, Redigering og Innstillinger, også med engelsk tekst og flere varsler samtidig («+N» åpner dem).
- [ ] **v0.36 nivåmåleren på ekte lydkort:** måleren følger det du hører (Før/Etter), toppmerket står ~1,5 s, og måleren faller til ro i stillhet. «Klipper · N» på et opptak som faktisk klipper, og at merkene stemmer med der det høres.
- [ ] **v0.36 klippeskanning på en 90 minutter lang fil:** tid og minne for `editor_clip_scan`, og at den avbrytes når et opptak starter.
- [ ] Øvrige riggpunkter som alt sto åpne fra v0.30.x (Mac-boksen, Windows-boksen, videorunden, klappetesten over 90 min, Bluetooth-forsinkelse på spillehodet) — se [RIG-DAY.md](RIG-DAY.md).

## Åpent — eier (Richard)

- [ ] Legg gjerne «macOS check + test» til de påkrevde sjekkene på `main` (den døde VAD-sjekken ble fjernet 2026-11-26; påkrevd nå: «Lint, typecheck & test», «Build Tauri app (no bundle)», «Playwright e2e (renderer harness)», «Windows check + test», «Dependency audit»).
- [ ] Notarisering: godta Apples oppdaterte avtale, sett `NOTARIZE_MAC=true` ([NEEDS-RICHARD](archive/NEEDS-RICHARD.md) §Release blockers).
- [ ] Windows-kodesigneringssertifikat (valgfritt; fjerner SmartScreen-advarselen).
- [ ] Sletting av lagrede adresser og rivingen av `notify.sundaysuite.app` i `sunday-telemetry`, når flåten er på v0.23.0 eller nyere.
- [ ] **Første søndag på v0.39.0 (stabil):** en ekte gudstjeneste gjennom `SMOKE-TEST.md` og helseporten i [RELEASE-CHECKLIST](RELEASE-CHECKLIST.md) §6a. Opptakskjernen er endret (filbytte, sjekk etter dvale, papirkurv) og går rett til stabil; les `ROLLBACK.md` på forhånd.
- [ ] **Riggtest av planleggeren (v0.33.0):** Mac i dvale over natten med lukket vindu (opptaket starter, `pmset repeat` står etter 3+ uker); Windows i dvale med appen avsluttet (oppgaven `SundayRec\Wake-<bruker>` vekker og starter appen; aldri kjørt på ekte PC, heller ikke NSIS-avinstallasjonskroken); lydkort trukket ut ved T−30 (varsel + standardmikrofon); «Test planen» med lyd og video; én slot med video 720p og én bare lyd.

## Kjent og akseptert

- Intel/universal Mac-bygg finnes ikke (bare Apple Silicon).
- Jingler (intro/outro) nivåjusteres til −16 LUFS når Auto-nivå ELLER «Podkastklar lyd» er på (med Auto på følger de glideren, med bare Podkast er trimmen 0); med begge av går de inn uendret fra disk, og rå gevinst legges ikke på jingler. Forhåndslyttingen har en fast −1 dBFS toppbegrenser etter live-gevinsten, ikke eksportens fulle sann-topp-begrenser med lookahead; topper kan derfor låte litt annerledes enn eksporten.
- Videoopptak har en kort pause ved filbytte; rene lydopptak mister ingenting.
- Varsel til mobil (ntfy/Pushover) er ikke planlagt — se [VARSLING.md](VARSLING.md) §Senere.
- Testen `recorder::native_capture::segment::tests::split_gap` har en gang hengt mer enn 15 minutter i `cargo test --workspace`, men går på ca. 45 s alene. Alle `split_gap`-testene og rundt førti editor-/ffmpeg-tester deler ÉN prosess-global `ENV_LOCK` (en `std::sync::Mutex` som holdes over `.await`), så de kjører etter hverandre; en treg eller sultet kjøring ser ut som et hengt. Ikke gjenskapt i F7 (full gate på 282 s). Skjer det igjen: kjør `cargo test -p sundayrec --lib recorder::native_capture -- --test-threads=1` og se hvilken test som står.
