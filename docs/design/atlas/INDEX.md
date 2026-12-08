# Atlas — SundayRec slik appen ER

Hvert bilde er ett skjermbilde av appen slik den står i **v0.32.0-beta.1 — «én flate»**:
to flater (**Ta opp** og **Opptak**) og et tannhjul. Alt som før var egne sider er
flyttet dit det brukes — lydkilde, mappe og kvalitet i **lydarket**, planen og
bryterne i **ukestripa** nederst på Ta opp, formatet og intro/outro i
**eksportarket**, språk, oppdatering og statistikk i **tannhjulet** — og opptaket
selv er «bare opptaket» (**opptaksmodus** med hold-for-stopp). Skissen som ble
bygget etter ligger i [`../en-flate/`](../en-flate/). Ingenting her er et
forslag — dette er den visuelle regresjonsbasen. Scene-id-ene som het
`innstillinger--*` og `plan--*` er erstattet av `tannhjul--*`,
`lydark--*` og `strip--*`; de som lever (`opptak--*`, `redigering--*`,
`eksport--*`, `forste-gang--*`, `skallet--*`) beholder navnet.

Arkivet fra v0.15 ligger i [`../atlas-v015/`](../atlas-v015/INDEX.md), sammen
med IA-uttrekket i [`../ATLAS.md`](../ATLAS.md). De to viser appen slik den
VAR, og skal ikke forveksles med denne mappa.

**Vindu:** 1180×760 (Tauri-vinduets standardstørrelse). Hovedscenene er i
tillegg fotografert på 1000×760 — en smalere maskin enn standard — med suffikset
`--1000x760` (norsk bare: om en layout overlever bredden er ikke et
språkspørsmål). Sider som ruller forbi vindushøyden har
et `--full`-skudd som viser hele siden (vindushøyden settes til innholdets
høyde; Playwrights egen `fullPage` gir ingenting her, fordi appen ruller inne i
`#main`, ikke i dokumentet).

**Språk:** `no/` og `en/`. De fem andre språkene i språkvelgeren er satt på
pause og er ikke fotografert.

**Total størrelse:** 4.2 MB i 139 PNG-er. Komprimert med `magick mogrify -colors 256`: 4.6 MB → 4.2 MB.

## Kjøre på nytt

```bash
npm run atlas                    # hele atlaset (starter Vite selv, port 1421)
npm run atlas -- -g "editor"     # bare scener som matcher
SUNDAYREC_ATLAS_PORT=1431 npm run atlas   # når 1421 er opptatt
```

Atlaset er bevisst utenfor `npm run check` og utenfor CI: det er et
fotoapparat, ikke en port. `playwright.config.ts` ignorerer `e2e/atlas/` med
en regex (`npx playwright test --list | grep -c atlas` skal gi 0).

**Egen port med vilje.** Nettleser-tieren bruker `SUNDAYREC_E2E_PORT` (1420);
atlaset bruker `SUNDAYREC_ATLAS_PORT` (1421), begge med `--strictPort`. Uten
det ville en fotografering startet mens `npm run e2e` kjører festet seg til
DEN serveren gjennom `reuseExistingServer` — og i en worktree fotografert et
annet utsjekk enn det man står i.

**To kjøringer skal gi identiske filer.** Klokka er låst, VU-pakkene er
konstante og animasjonene er ferdige før lukkeren går. Diff-er
`shasum`-summene etter to kjøringer: en fil som endrer seg uten at koden gjorde
det, er en scene som ikke står stille.

## Scener

### Ta opp

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `opptak--kald` | Kald start — ingen lydkilde valgt ennå | ingen `deviceId`; den store knappen er sperret og sier hvorfor | — | — | — |
| `opptak--klar` | Klar — kilde-brikka med L/R-måler, den store knappen, og ukestripa med «Neste» | `deviceId:x32` + én fast tid + `scheduler_status.next`; måleren settles | — | — | — |
| `opptak--kilde-borte` | Kilden er valgt, men ikke til stede nå | `list_audio_devices` uten `x32`; Start er ÅPEN, med advarsel | — | — | — |
| `opptak--kamera-live` | Kamera på — bildet fyller flaten, med kameranavn, måler i kanten og liten opptaksknapp | `videoEnabled:true` + `camera_preview_start`-fixtur og en ekte JPEG ned kanalen | — | — | — |
| `opptak--kamera-valg` | Kamera på — popoveren bak den lille pila: kamera og egen lydfil | som over, så klikk `record-camera-more` | — | — | — |
| `opptak--kamera-nektet` | Kamerabildet — fasen `denied` (OS-et sa nei) | `camera_preview_start` som svarer «camera access is not allowed» | — | — | — |
| `opptak--kamera-borte` | Kamerabildet — det lagrede kameraet finnes ikke | `videoDeviceName` som ikke er i bakendens kameraliste | — | — | — |
| `opptak--banner-avbrutt` | Banner: opptaket ble avbrutt, med grunnen i klartekst | `emit('recording-error', { code: 'device_disconnected' })` | — | — | — |
| `opptak--banner-lite-plass` | Banner: under to timer igjen på disken | `get_disk_space.freeBytes = 200 MB` | — | — | — |
| `opptak--banner-gikk-glipp` | Banner: et planlagt opptak ble aldri tatt | `emitEvent('scheduler://missed', [{ at, label }])` | — | — | — |
| `opptak--banner-forhandssjekk` | Banner: forhåndssjekken fant noe å se på | `media_permissions.microphone = denied` + ett `run_preflight`-funn | — | — | — |
| `opptak--samtykkekort` | Samtykkekortet — det ene spørsmålet om diagnosedata | `telemetry_consent_get.needsPrompt = true` | — | — | — |
| `opptak--kvittering` | Kvitteringen etter et ferdig opptak | `emit('recording-finished', { path })` | — | — | — |

### Lydarket

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `lydark--enhet` | Lydarket — enhetskort, kanalpar og stor L/R-måler | `?goto=settings:sound` → `record` + panelet `source` | — | — | — |
| `lydark--mer` | «Mer» utfoldet — mappe, kvalitet og de fem flisene (Før, Stille, Del, Rydd, Maks) | `?goto=settings:engine` → panelet `source-more`; alle fem flisene på | — | — | — |
| `lydark--mer-flisene-av` | «Mer» utfoldet — alle fem flisene av, «Av» står under dem | som over, med alle fem verdiene på 0 | — | — | — |

### Ukestripa

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `strip--pille` | Uten faste tider: den faste ukelista med «Ingen faste opptak» og Ukeplan-knappen | `slots: []` | — | — | — |
| `strip--lukket` | Lukket stripe — mini-uke, «Neste: søndag 11:00», nedtelling og de fire statusikonene | én fast tid + `scheduler_status.next`, Auto på | — | — | — |
| `strip--lukket-auto-av` | Lukket stripe med tider men Auto AV — dempet, «Automatisk opptak er av» | `slots` satt, `autoRecordEnabled:false` | — | — | — |
| `strip--apen` | Åpen stripe — de fire flisene og ukevisningen, «Neste» fremhevet, ett opptak denne uka ikke tatt opp | `?goto=plan`; tre tider, `scheduler_status.next` på søndagen, `emitEvent('scheduler://missed')` | — | — | — |
| `strip--blokk` | Åpen stripe — redigeringen åpen ved siden av en valgt blokk | som over, så et trykk på søndagsblokka | — | — | — |
| `strip--tom-uke` | Åpen stripe med tom uke — «Hold og dra», ingen faste tider ennå | `?goto=plan`, `slots: []` | — | — | — |
| `strip--auto-uten-tider` | Auto på i en tom uke — flisen lyser ikke og sier «Ingen tider» (ingen tid er funnet på) | `?goto=plan`, `autoRecordEnabled:true`, `slots: []` | — | — | — |
| `strip--vekking` | Vekk-panelet under flisene — bryter, hva maskinen kan, «Legg inn vekking», prøv og logg | `wake_capabilities`; klikk Vekk-flisa `strip-tile-wake` | — | — | — |
| `strip--varsel` | Varsel-panelet — bryter, påminnelse, ✓ fra systemet og «Kom det?» etter testvarsel | `notification_permission:granted`; klikk Varsel-flisa, så «Send testvarsel» | — | — | — |
| `strip--varsel-av-i-systemet` | Varsler slått på, men blokkert i systemet — rød flis «Blokkert», panelet tilbyr systeminnstillingene | `notification_permission:denied`; Varsel-flisa, så bryteren | — | — | — |

### Opptaksmodus

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `opptaksmodus--lyd` | Det tas opp uten kamera — enorm klokke, bred L/R-måler, «Hold» og «Til du stopper» | `emit('recording-overlay-stop', {state:'recording'})`, klokka +42 min | — | — | — |
| `opptaksmodus--kamera` | Det tas opp med kamera — bildet i ramme med rød kant, klokka som brikke, loddrett måler | som over med `videoEnabled`, og en ekte JPEG ned kamerakanalen FØR opptaket (overlegget arver bildet) | — | — | — |
| `opptaksmodus--stopper-om` | Planlagt stopp om 15 minutter — «Stopper 11:52» med «+30» og «∞» | `scheduled_stop_ms` = klokka + 57 min, så klokka flyttes til +42 | — | — | — |
| `opptaksmodus--stillhet` | Stillhetsvarsel som liten ikon + ord-brikke øverst | overlegget oppe, så `emit('recording-silence', …)` | — | — | — |
| `opptaksmodus--skjermleser-stopp` | Stopp-bekreftelsen som VoiceOver/Narrator får i stedet for holdet — «Fortsett å ta opp» er primærvalget | overlegget oppe, så et `click` uten pekertrykk (`detail: 0`) på `overlay-stop` | — | — | — |

### Opptak og redigering

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `redigering--bibliotek` | Lista med opptak — mini-bølgeform, dato, lengde, notat | tre rader i `recordings_list`, én med notat | — | — | — |
| `redigering--bibliotek-tomt` | Lista er tom — og sier hva man gjør nå | `recordings_list: []` | — | — | — |
| `redigering--sok-ingen-treff` | Søket ga ingen treff | fyll `library-search` med «finnesikke» | — | — | — |
| `redigering--papirkurv` | Papirkurven (ikon oppe til høyre, med antall) — med «tømmes om N d» | to rader i `trash_list`, så klikk søppelikonet `library-trash-open` | — | — | — |
| `redigering--papirkurv-tom` | Papirkurven er tom | `trash_list: []`, så klikk søppelikonet `library-trash-open` | — | — | — |
| `redigering--klipp` | Redigering, låst skjerm (lydopptak) — nivåmåler og klippmerker, bølgeform med to håndtak, transport med Før/Etter, og verktøyraden nederst: kutt til venstre, lyd (Auto-nivå, Juster, Podkastklar, Lyd) til høyre | `openEditorWithRecording` på det fikstursydde opptaket | — | — | — |
| `redigering--lyd` | «Lyd»-gardinet nedenfra, over verktøyraden — NIVÅ, PODKASTKLAR (Fjernet: …) og MÅLT (før/etter, begrenser) | åpne opptaket, så klikk `editor-sound-open` | — | — | — |
| `redigering--komprimert` | Redigering i et lavt vindu (1280×720) — strammere avstander; Juster, Podkastklar og Ferdig lengde bor i «Lyd …»-gardinet | vinduet settes til 1280×720, så åpnes opptaket | — | — | — |
| `redigering--markering` | Dra i bølgeformen — markering med boblen «Klipp» og lengden | åpne, så dra over bølgeformen fra 30 % til 40 % | — | — | — |
| `redigering--kuttliste` | Et klipp er gjort — skravert område med angre-knapp, og kuttlista under | åpne, dra en markering, trykk «Klipp» | — | — | — |
| `redigering--stillhetsforslag` | Stillhetsforslag — stiplede områder med «Godta» og «Avvis»; ingenting er klippet | `editor_peaks` med to stillheter, så klikk `editor-silence` | — | — | — |
| `redigering--video` | Redigering av et videoopptak — stor 16:9-ramme, bølgeformen under, og den ene transporten (spill, tid, Inn/Ut, Før/Etter) under den | `editor_load_recording.hasVideo = true`; `<video>` har ingen fil å vise i nettleseren, så rammen står svart | — | — | — |
| `redigering--laster` | Arbeidsflaten laster — «Analyserer …» | `editor_load_recording` som aldri svarer | — | — | — |
| `redigering--feil` | Arbeidsflaten kunne ikke åpne fila | BÅDE `editor_load_recording: null` OG `editor_peaks: null` — toppene er en ANDRE kilde til varighet | — | — | — |

### Eksportarket

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `eksport--valg` | Eksportarket (sideark fra høyre) — formatkortene MP3 «Podkast» og WAV «Arkiv», de tre flisene, mappe og «Lagre» | åpne opptaket, så klikk `editor-export-open` | — | — | — |
| `eksport--video` | Eksportarket for et videoopptak — MP4 «Video» er med som tredje kort; med det valgt står intro/outro dempet | `hasVideo = true`, så klikk MP4-kortet | — | — | — |
| `eksport--jingler` | Intro og outro valgt — filnavn på flisene | innstillingene har `editorIntroPath` og `editorOutroPath`; åpne opptaket, så klikk `editor-export-open` | — | — | — |
| `eksport--jingle-meny` | Hjørneknappen på Intro-flisen — «Velg en annen fil» og «Fjern» | som over, så klikk `export-jingle-intro-more` | — | — | — |
| `eksport--kjorer` | Eksporten kjører — 40 %, med avbryt | `editor_export` som henger (`EXPORT_HELD`) + `emit('editor-export-progress', {pct:40})` | — | — | — |
| `eksport--kvittering` | Kvitteringen — fila som ble laget, og hvor den ligger | `editor-export-go` med `editor_export` som svarer med én gang | — | — | — |

### Tannhjulet

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `tannhjul--kort` | Tannhjulet åpent over siden man kom fra — Språk, Oppdatering, Anonym statistikk og Om | `?goto=settings` (kortet ligger over `underlay`) | [`no/tannhjul--kort.png`](no/tannhjul--kort.png) | [`en/tannhjul--kort.png`](en/tannhjul--kort.png) | [`no/tannhjul--kort--1000x760.png`](no/tannhjul--kort--1000x760.png) |
| `tannhjul--oppdatering-klar` | Oppdateringsraden: en versjon er lastet ned og venter | `emit('update-downloaded', { version })` | [`no/tannhjul--oppdatering-klar.png`](no/tannhjul--oppdatering-klar.png) | [`en/tannhjul--oppdatering-klar.png`](en/tannhjul--oppdatering-klar.png) | — |
| `tannhjul--oppdatering-feilet` | Oppdateringsraden: sjekken gikk ikke | `emit('update-error', 'boom')` — en BAR streng, ikke et objekt | [`no/tannhjul--oppdatering-feilet.png`](no/tannhjul--oppdatering-feilet.png) | [`en/tannhjul--oppdatering-feilet.png`](en/tannhjul--oppdatering-feilet.png) | — |
| `tannhjul--statistikk` | «Vis hva som sendes» på anonym statistikk — hele nyttelasten | `telemetry_preview_payload` + klikk `adv-diag-preview` | [`no/tannhjul--statistikk.png`](no/tannhjul--statistikk.png) | [`en/tannhjul--statistikk.png`](en/tannhjul--statistikk.png) | — |
| `tannhjul--lisenser` | Om › «Vis lisenser» — de medfølgende lisensene i en ramme | `licenses_notices` med en kort tekst, så klikk `adv-licenses-open` | [`no/tannhjul--lisenser.png`](no/tannhjul--lisenser.png) | [`en/tannhjul--lisenser.png`](en/tannhjul--lisenser.png) | — |

### Første gang

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `forste-gang--1-lyd-lukket` | Hint 1 av 3 under kilde-brikka — lydporten er LUKKET: «Neste» venter på lyd | `onboardingDone:false`, ingen VU-pakker | — | — | — |
| `forste-gang--1-lyd-apen` | Hint 1 av 3 — lydporten er ÅPEN: vi hører noe | `emit('vu-levels', { peak_dbfs: [-20,-20] })` — over −50 dBFS | — | — | — |
| `forste-gang--2-mappe` | Hint 2 av 3 — hvor skal opptakene? (lydarket åpnes med «Mer», mappe-raden pulserer) | «Fortsett uten lyd», så ett steg fram | — | — | — |
| `forste-gang--3-plan` | Hint 3 av 3 — faste opptak, over kalenderknappen | «Fortsett uten lyd», så to steg fram | — | — | — |

### Skallet

| Scene-id | Tilstand | Oppskrift | no | en | Ekstra |
| --- | --- | --- | --- | --- | --- |
| `skallet--status-ingen-kilde` | Statuslinja: «ingen lydkilde valgt» (gul) | ingen `deviceId` | — | — | — |
| `skallet--status-lite-plass` | Statuslinja: «lite plass igjen» (gul) — slår «ingen kilde» | `freeBytes = 200 MB` og ingen valgt kilde samtidig | — | — | — |
| `skallet--status-neste` | Statuslinja: «neste opptak …» (grå) | kilde valgt + `autoRecordEnabled` + `scheduler_status.next` | — | — | — |
| `skallet--status-klar` | Statuslinja: «alt er klart» (grønn) | kilde valgt, plass på disken, ingenting planlagt | — | — | — |
| `skallet--oppdateringsbanner` | Oppdateringsstripa — over den siden man ER på | `emit('update-available', { version })` på Opptak | — | — | — |
| `skallet--hydreringsfeil` | Innstillingene kunne ikke leses — aldri stille standardverdier | `settings_get` kaster; feilstripa står under overskriften | — | — | — |

**Ikke fotografert i denne kjøringen:** `opptak--kald`, `opptak--klar`, `opptak--kilde-borte`, `opptak--kamera-live`, `opptak--kamera-valg`, `opptak--kamera-nektet`, `opptak--kamera-borte`, `lydark--enhet`, `lydark--mer`, `lydark--mer-flisene-av`, `strip--pille`, `strip--lukket`, `strip--lukket-auto-av`, `strip--apen`, `strip--blokk`, `strip--tom-uke`, `strip--auto-uten-tider`, `strip--vekking`, `strip--varsel`, `strip--varsel-av-i-systemet`, `opptak--banner-avbrutt`, `opptak--banner-lite-plass`, `opptak--banner-gikk-glipp`, `opptak--banner-forhandssjekk`, `opptak--samtykkekort`, `opptak--kvittering`, `opptaksmodus--lyd`, `opptaksmodus--kamera`, `opptaksmodus--stopper-om`, `opptaksmodus--stillhet`, `opptaksmodus--skjermleser-stopp`, `redigering--bibliotek`, `redigering--bibliotek-tomt`, `redigering--sok-ingen-treff`, `redigering--papirkurv`, `redigering--papirkurv-tom`, `redigering--klipp`, `redigering--lyd`, `redigering--komprimert`, `redigering--markering`, `redigering--kuttliste`, `redigering--stillhetsforslag`, `redigering--video`, `redigering--laster`, `redigering--feil`, `eksport--valg`, `eksport--video`, `eksport--jingler`, `eksport--jingle-meny`, `eksport--kjorer`, `eksport--kvittering`, `forste-gang--1-lyd-lukket`, `forste-gang--1-lyd-apen`, `forste-gang--2-mappe`, `forste-gang--3-plan`, `skallet--status-ingen-kilde`, `skallet--status-lite-plass`, `skallet--status-neste`, `skallet--status-klar`, `skallet--oppdateringsbanner`, `skallet--hydreringsfeil`.

## Riggtest før neste slipp

Det som bare en ekte maskin kan bevise står i [`docs/PLAN.md`](../../PLAN.md)
under «Åpent — rigg trengs» og i [`docs/SMOKE-TEST.md`](../../SMOKE-TEST.md).
For «én flate» er det særlig: kamerabildet på 1280 px / 12 bilder i sekundet på
en svak Windows-PC, H.264-avspilling i redigeringen (WKWebView og WebView2),
hold-for-stopp med VoiceOver og Narrator, første gang på en fersk maskin, og
planlagt opptak med «+30» og «∞» på ekte utstyr. Teksten på bildene her skal i
tillegg leses av noen som snakker språket (no og en).

## Hvordan scenene lages

Scenetabellen ligger i `e2e/atlas/scenes.ts`. Hver scene er
`{ fixtures, settings, goto }` gjennom `e2e/harness.ts` (api-shim-sømmen),
pluss eventuelle klikk mot `data-testid`. `e2e/atlas/harness.ts` legger til
det den vanlige nettleser-tieren ikke har:

1. **Backend-hendelser.** En stor del av tilstandene males av en Tauri-event,
   ikke av et kall: opptaksmåleren (`recording://levels`), tapt-opptak-kortet
   (`scheduler://missed`), forhåndssjekken (`scheduler://preflight`),
   nedtellingen før auto-stopp, oppdateringsbanneret. Brua er
   `e2e/events.ts` — den samme de vanlige spec-ene bruker — og den må
   installeres FØR `boot()`. `emit`/`emitEvent` returnerer hvor mange
   lyttere som tok imot; **0 lyttere feiler scenen**, slik at atlaset ikke
   fotograferer feil skjerm i stillhet.
2. **En fast klokke.** `page.clock.setFixedTime` låser `Date.now()` til
   søndag 23. august 2026 kl. 10:55, slik at «om 3 dager», «for 2 timer siden»
   og opptakstelleren er de samme i to kjøringer.
3. **`settle()`.** `toBeVisible()` betyr IKKE «malt»: Playwrights synlighet
   er boks + `display`/`visibility`, og sier ingenting om OPACITY. Så
   fotografen venter til hver endelige animasjon og overgang er ferdig
   (uendelige — spinnere — er unntatt, ellers ville en travel skjerm aldri falt
   til ro), og deretter én `requestAnimationFrame` for rendererens egne
   malere (VU-barene, waveform-canvaset).
4. **VU-pakker som har konvergert.** `settleVu` sender identiske pakker til
   utjevningen har stabilisert seg og stopper — måleren holder siste malte
   posisjon, fordi det er pakkene som driver malingen.
