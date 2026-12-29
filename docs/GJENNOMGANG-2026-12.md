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

## Ikke prøvd på ekte utstyr

Filbytte med frakoblet lydkort er prøvd med en falsk lydkilde, ikke med en ekte mikser. Windows er
ikke prøvd.
