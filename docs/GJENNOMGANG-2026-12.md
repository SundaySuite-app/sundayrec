# Gjennomgang desember 2026 (mot v0.39.0)

Full gjennomgang av funksjoner og kode. Utgangspunktet er v0.38.0 (`5f180cf0`).

- **Rettet**: feilen er bekreftet med en test som feiler på gammel kode, eller med en konkret
  hendelsesrekke, og er rettet.
- **Avvist**: så ut som en feil, men er det ikke, eller er dekket et annet sted.
- **Mistanke**: ikke bekreftet, og derfor ikke rettet.

## Fase 1: feil funnet under planleggingen

| #   | Funn                                                                                                                                                     | Status | Bevis                                                                   |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | ----------------------------------------------------------------------- |
| 1   | «Prøv igjen» virket ikke når innstillingene ikke kunne leses: banneret og skrivesperren sto til omstart.                                                 | Rettet | `settings-reread.test.ts` (feiler på v0.38.0)                           |
| 2   | Et planlagt opptak kunne falle bort uten beskjed når planen ikke kunne leses ved oppvåkning. Sjekken melder nå feil, og spørres igjen innen 30 sekunder. | Rettet | sperretesten i `settings/mod.rs`                                        |
| 3   | Opptaket ble avsluttet hvis lydkortet ikke åpnet på første forsøk ved filbytte. Nå tar vanlig gjenoppkobling over.                                       | Rettet | `a_split_whose_reopen_fails_once_still_delivers_both_parts`             |
| 4   | Delen før et slikt brudd ble ikke levert før neste oppstart.                                                                                             | Rettet | samme kodevei som 3                                                     |
| 5   | Varsel av stoppet ikke påminnelsen.                                                                                                                      | Rettet | `the_reminder_follows_the_one_notify_switch`                            |
| 6   | Klippene kunne forsvinne når et opptak ikke lot seg flytte til papirkurven.                                                                              | Rettet | `a_recording_that_will_not_move_keeps_its_cuts_beside_it`               |
| 7   | Før-opptaket var med i målt lengde, men ikke i forventet, så lydtap kunne skjules. Varigheten i biblioteket manglet det også.                            | Rettet | `the_library_length_includes_the_pre_roll`                              |
| 8   | Mislyktes den separate lydfila, ble kilden slettet uten beskjed. Nå beholdes lyden som WAV.                                                              | Rettet | `a_failed_separate_audio_file_falls_back_to_the_lossless_sound`         |
| 9   | Blokkerte systemvarsler vises ikke på flisa når Varsel er av.                                                                                            | Avvist | planhelse melder «Varsler er av» når det finnes en plan, uansett bryter |
| 10  | Standardverdier brukt når innstillingene ikke kunne leses (17 steder). Fire steder står igjen, hvert med en grunn.                                       | Rettet | sperretesten i `settings/mod.rs`                                        |

## Funnet underveis i fase 1

| Funn                                                                                                                                       | Status        | Bevis                                                             |
| ------------------------------------------------------------------------------------------------------------------------------------------ | ------------- | ----------------------------------------------------------------- |
| Et raskt Escape rett etter at et ark, gardin eller panel åpnet, gikk tapt. Dette var også årsaken til den ustabile `editor-locked`-testen. | Rettet        | ny e2e-test (feiler på v0.38.0), 720 av 720 ved gjentatt kjøring  |
| Ved filbytte kunne appen gå over til en annen mikrofon på et løst navnetreff.                                                              | Rettet        | `no_reopen_inside_a_session_searches_for_another_device`          |
| En del som aldri fikk lyd, ble levert som «tomt opptak».                                                                                   | Rettet        | `a_part_that_never_opened_is_left_out_when_the_session_ends`      |
| En halv kopi ble liggende i papirkurven når disken ble full.                                                                               | Rettet        | ved lesing; `a_copy_that_fails_leaves_no_half_file_at_the_target` |
| Gjenopprettingstesten i `longrun` feilet i CI: bildet var 0,33 s lengre enn lyden. Lyden skrives til disk hvert 250. ms, så det er ventet. | Testen rettet | grensen følger `FLUSH_EVERY`                                      |
| Bekreftelsesdialogen setter fokus ett bilde senere enn den åpner.                                                                          | Avvist        | pausen hindrer at et holdt Enter godtar dialogen                  |

## Fase 2: resten av koden

| Funn                                                                                                                                                                                                       | Status | Bevis                                                                                  |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | -------------------------------------------------------------------------------------- |
| Kameravelgeren viste det første kameraet som valgt uten at det var lagret. Med ett kamera kunne det da ikke velges, og opptaket gikk uten bilde. Det samme skjedde når det valgte kameraet var koblet fra. | Rettet | `stage.spec.ts` «kameralista viser ikke et kamera som valgt når …» (feiler på v0.38.0) |
| Kameralista ble lest én gang per oppstart, så et kamera koblet til etterpå fantes ikke.                                                                                                                    | Rettet | `stage.spec.ts` «et kamera koblet til mens appen er åpen …»                            |
| «Plass til …» regnet med MP3-størrelsen, men lyden skrives som WAV mens det tas opp, og video var ikke med. «Lite plass igjen» kom derfor først etter at opptakeren hadde stoppet.                         | Rettet | `disk.test.ts`                                                                         |
| En tom del under et opptak ble meldt som at hele opptaket var feilet.                                                                                                                                      | Rettet | ved lesing                                                                             |
| Kunne ikke raden skrives til biblioteket, ble opptaket borte fra lista uten beskjed. Nå prøves det igjen, og det sies fra. Gjelder også gjenopprettede opptak.                                             | Rettet | `a_history_row_refused_once_is_written_on_the_next_try`; varselet selv er ikke testet  |
| Et kort planlagt opptak som alt var over da maskinen våknet, ble ikke meldt som tapt.                                                                                                                      | Rettet | `a_short_slot_that_already_ended_is_missed_and_not_still_startable`                    |
| «Vekk» sto som av når status ikke kunne leses.                                                                                                                                                             | Rettet | `status-honesty.spec.ts`, `plan-health.spec.ts`                                        |
| Manuell start brukte standardverdier når innstillingene ikke kunne leses.                                                                                                                                  | Rettet | sperretesten i `settings/mod.rs`                                                       |
| Et hopp i avspillingen gikk tapt når lydbehandlingen ble endret i samme øyeblikk.                                                                                                                          | Rettet | `a_seek_followed_by_a_chain_change_in_the_same_burst_still_lands`                      |
| Et kutt lagt inn mens lydkortet åpnet, ble ikke hørt.                                                                                                                                                      | Rettet | `playback.test.ts`                                                                     |
| Papirkurven i den forrige opptaksmappa ble borte når mappa ble byttet.                                                                                                                                     | Rettet | `the_trash_of_the_previous_save_folder_is_still_found`                                 |
| Klippene fulgte ikke med når et opptak ble gjenopprettet under nytt navn.                                                                                                                                  | Rettet | `restored_companions_follow_a_recording_that_got_a_new_name`                           |
| «Avslutt likevel» spurte ikke på nytt om et opptak hadde startet mens spørsmålet sto åpent.                                                                                                                | Rettet | sperretest i `window.rs`                                                               |
| To lagringer samtidig kunne oppheve hverandre.                                                                                                                                                             | Rettet | `writers_at_the_same_time_do_not_undo_each_other`                                      |
| «Neste opptak» i menylinjemenyen sto på gammelt språk etter språkbytte.                                                                                                                                    | Rettet | `a_change_of_language_rewrites_the_next_recording_row`                                 |
| Oppdateringen kunne bli stående på «sjekker».                                                                                                                                                              | Rettet | ved lesing                                                                             |
| Notatene i biblioteket («Separat lydfil», «Gjenopprettet …») var norske også i engelsk app.                                                                                                                | Rettet | `library-core.test.ts`                                                                 |

### Funnet i fase 3

| Funn                                                                                                   | Status | Bevis                                                                               |
| ------------------------------------------------------------------------------------------------------ | ------ | ----------------------------------------------------------------------------------- |
| Nivåmåleren ble stående på siste verdi når lyden falt ut under et opptak, og så ut som om det kom lyd. | Rettet | `record.spec.ts` «måleren faller til bunn når nivåene slutter å komme under opptak» |

### Avvist

- Stopp ved stillhet på tvers av filbytte, vakthundens nøkler uten dato, mellomlageret for «Vekk».
- Overlappende start av nivåmåleren: skjermsiden kjører start og stopp i én kø.
- Grensen på 100 avlyste datoer: datoer som er passert ryddes bort først.

### Mistanker

- **Windows:** `wait_for_event` i `crates/camera-mediafoundation` venter uten tidsgrense på den ene
  kameratråden. Et kamera som aldri svarer kan låse kameralista til appen startes på nytt.
- En feilrapport kan bli stående i køen hvis samtykket trekkes idet den lages. Den sendes ikke.
- Noen varsler fra Rust har norsk reservetekst. Skjermen oversetter etter kode.

### Valg som er eierens

- **Full disk med kamera på.** Opptakeren stopper ved 500 MB ledig og holder ikke av plass til den
  ferdige videofila. Går disken full, leveres lyden, og bildet ligger igjen som egen fil ved siden
  av. Å stoppe tidligere ville gitt en hel video, men kortere lyd.
- **Bølgeformen på lange opptak** tegner én av mange topper per piksel. Korte, høye topper kan mangle
  til man zoomer inn.

## Fase 3: død kode

- **Lydbiblioteket:** 14 filer og effekter appen ikke bruker er fjernet (ca. 7 800 linjer). Lisensen står.
- **Skjermdelen:** seks komponenter og rundt 60 funksjoner uten kaller, og 15 tekster per språk.
- **Rust:** rundt 50 funksjoner uten kaller. Hjelpere bare testene bruker, er merket `#[cfg(test)]`.
  Hver av dem ble sjekket mot «skulle denne vært koblet til?». Ingen var en glemt sikring.
- **Ny sjekk:** `npm run unused-exports` kjører i CI.
- **Står igjen med vilje:** kameradeler som `examples/camera_probe.rs` og testene bruker, og
  `sanitize_code`, som er regelen feltet `code` i feilrapporten skal følge.

## Fase 4: store filer delt

Bare flytting, ingen endret oppførsel. Samme antall tester før og etter: 1353 i
appen, 1677 enhetstester og 466 i nettleseren.

| Fil                   | Før  | Nå  | Nye filer                                                                               |
| --------------------- | ---- | --- | --------------------------------------------------------------------------------------- |
| `editor/mod.rs`       | 8881 | 578 | `sidecar`, `sweep`, `engine`, `load`, `analysis`, `export`, og testene for seg          |
| `scheduler/mod.rs`    | 4117 | 290 | `supervisor`, `watchdog`, `start`, `preflight`, `missed`, `notices`, og testene for seg |
| `app/lib/api-shim.ts` | 1849 | 83  | `shim-ipc`, `shim-events` og én fil per område                                          |
| `WeekView.tsx`        | 1835 | 648 | `WeekBlock`, `SlotEditor`, `use-week-drag`, `week-shared`                               |

- `shim-ipc.ts` er nå den eneste fila som henter Tauris kjernepakke.
- Testen som passer på at alle planlagte starter går gjennom den felles
  overtakelsen, leser nå alle filene i planleggeren. Den hadde aldri sett
  prøveplanen, som også gjør det riktig.

## Fase 5: avhengigheter

- De tre åpne samle-PR-ene fra Dependabot (#482, #483, #487) er tatt inn samlet, med fersk lisensfil.
- **SQLite er oppdatert** til versjonen som retter CVE-2026-119375. Unntaket i `.cargo/audit.toml` er
  fjernet, fordi `sqlx` 0.9.1 nå tillater den nye versjonen.
- `rustls` har merket `ring` som utgått fordi den mangler kvantesikre algoritmer. Vi beholder den:
  oppdatereren bruker den samme, og et bytte ville gitt to krypteringsbiblioteker i appen.
- **Ikke tatt nå:** preact 11 (#458), windows-core (#459), ringbuf (#460) og parking_lot (#461).

## Ikke prøvd på ekte utstyr

Filbytte med frakoblet lydkort er prøvd med en falsk lydkilde, ikke med en ekte mikser. Windows er
ikke prøvd.
