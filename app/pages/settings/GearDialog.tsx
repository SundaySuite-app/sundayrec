/**
 * Tannhjulet — INNSTILLINGER som et sidegardin (440 px, full høyde) over siden
 * man kom fra («Låst skjerm»). Fem rader, hver med et ikon og ett ord:
 *
 *   Språk · Oppdatering · Vindu · Anonym statistikk · Om
 *
 * Alt annet som en gang bodde her flyttet dit det hører til: lyd, mappe og
 * kvalitet i lydarket på TA OPP, tidsplan og varsler i ukestripa.
 *
 * ## Ruten, ikke en egen tilstand
 *
 * `route.page === "settings"` ER «tannhjulet er åpent». Skallet viser siden
 * under (`underlay`) bak sløret, `inert`, og lukking (`closeGear`) går tilbake
 * dit. Gamle lenker (`?goto=settings:<anker>`) som ikke har flyttet til et ark
 * lander her, og raden ankeret peker på pulserer.
 *
 * ## Arkkontrakten
 *
 * Samme som lydarket og eksportarket (`app/ui/sheet-behavior.ts`): fokus inn
 * ved åpning og tilbake til tannhjulet ved lukking, Esc og trykk på sløret
 * lukker, Tab fanges. En åpen bekreftelsesdialog (beta-valget, «Slett mine
 * data») eier Escape selv.
 */

import { t } from "../../i18n";
import { closeGear } from "../../router/router";
import { Curtain } from "../../ui/Curtain/Curtain";
import { activeDialog } from "../../ui/dialog";
import { AboutRow } from "./gear/AboutRow";
import styles from "./gear/gear.module.css";
import { LanguageRow } from "./gear/LanguageRow";
import { TelemetryRow } from "./gear/TelemetryRow";
import { UpdateRow } from "./gear/UpdateRow";
import { WindowRow } from "./gear/WindowRow";

export function GearDialog() {
  return (
    <Curtain
      side="right"
      open
      testId="gear-dialog"
      closeTestId="gear-close"
      scrimTestId="gear-scrim"
      title={t("app.gear.title")}
      icon="gear"
      onClose={closeGear}
      escapeBlocked={() => activeDialog.peek() !== null}
      returnFocus={() =>
        document.querySelector<HTMLElement>('[data-testid="nav-settings"]')
      }
    >
      <div class={styles.rows} data-testid="gear-layer">
        <LanguageRow />
        <UpdateRow />
        <WindowRow />
        <TelemetryRow />
        <AboutRow />
      </div>
    </Curtain>
  );
}
