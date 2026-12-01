/**
 * Vindu — «Åpne maksimert når appen starter» (`startMaximized`, standard på).
 * Slås den av, åpner appen et sentrert vindu (1280×800) i stedet for å fylle
 * skjermen. Gjelder ved NESTE oppstart; ingenting flytter seg mens du sitter her.
 */

import { t } from "../../../i18n";
import { useSetting } from "../../../settings/use-setting";
import { Receipt } from "../../../ui/Receipt/Receipt";
import { Toggle } from "../../../ui/Toggle/Toggle";
import { GearRow } from "./GearRow";
import styles from "./gear.module.css";

export function WindowRow() {
  const maximized = useSetting("startMaximized", { kind: "toggle" });
  return (
    <GearRow
      testId="gear-row-window"
      anchors={["window"]}
      icon="laptop"
      title={t("app.gear.window")}
      sub={
        <>
          <span class={styles.version}>{t("app.gear.windowMax")}</span>
          <Receipt state={maximized.receipt} testId="gear-window-receipt" />
        </>
      }
      controls={
        <Toggle
          checked={maximized.draft === true}
          onChange={(next) => maximized.set(next)}
          disabled={maximized.busy}
          labelId="gear-window-label"
          testId="gear-window-toggle"
        />
      }
    />
  );
}
