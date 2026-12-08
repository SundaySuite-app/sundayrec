/**
 * Flisene i ukestripa: Auto, Oppstart, Vekk og Varsel — et 2×2-rutenett.
 *
 *   Auto      bryter (`role="switch"`) for `autoRecordEnabled`. Av/på sletter
 *             INGENTING: tidene blir stående i uka (dempet). Flisen LYSER bare
 *             med flagget OG minst én tid (`autoRecordOn`); på i en tom uke står
 *             «Ingen tider» under.
 *   Oppstart  bryter for `launchAtLogin`. OS-et er fasit (`syncLaunchAtLoginFromOs`).
 *   Vekk      trykk åpner panelet under flisene: bryter for `wakeFromSleep`,
 *             så `WakePopover` (registrer, prøv vekking, logg).
 *   Varsel    trykk åpner panelet: bryter for `notifyStart` + `notifyStop`,
 *             påminnelse (`reminderMinutes`) og systemlinja (`NotifyPanel`).
 *             Flisa sier selv om varsler er blokkert i systemet (rød kant, «!»).
 *
 * Panelet ligger UNDER flisene i samme kolonne (kolonnen blir bredere mens det
 * er åpent) — aldri over uka eller over andre fliser. Ett panel om gangen;
 * trykk på flisa igjen eller Esc lukker.
 *
 * Skriving går gjennom `useSetting`/`usePatch` (samme lagring, tilbakerulling og
 * feiltoast som resten av appen); ingen ny lagring.
 */

import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

import { t, tf } from "../../i18n";
import { usePatch } from "../../settings/use-patch";
import { useSetting } from "../../settings/use-setting";
import {
  notificationPermission,
  refreshNotificationPermission,
} from "../../state/notification-permission";
import { settings, syncLaunchAtLoginFromOs } from "../../state/settings";
import { Icon, type IconName } from "../../ui/Icon/Icon";
import { Toggle } from "../../ui/Toggle/Toggle";
import { autoRecordOn } from "../plan/schedule-core";
import { NotifyPanel } from "./NotifyPopover";
import { WakePopover } from "./WakePopover";
import styles from "./StripTiles.module.css";

/** Forhåndsvalgene for «påminnelse før opptak». 0 = ved start. */
export const REMINDER_CHOICES: readonly number[] = [0, 5, 10, 15, 30, 60];

/** Teksten for et påminnelsesvalg: «Ved start» eller «10 min før». */
export function reminderLabel(minutes: number): string {
  return minutes === 0
    ? t("app.strip.noReminder")
    : tf("app.setup.notify.minutes", { n: minutes });
}

type Panel = "wake" | "notify";

interface TileProps {
  icon: IconName;
  label: string;
  title: string;
  on: boolean;
  busy?: boolean;
  onPress: () => void;
  testId: string;
  /** Satt = flisa åpner et panel (ikke en bryter): `aria-expanded`. */
  expanded?: boolean;
  /** Liten linje under ordet («10 min før», «Blokkert»). */
  sub?: string;
  /** Rød kant og «!» — noe utenfor appen stopper funksjonen. */
  blocked?: boolean;
  children?: ComponentChildren;
}

function Tile({
  icon,
  label,
  title,
  on,
  busy,
  onPress,
  testId,
  expanded,
  sub,
  blocked = false,
  children,
}: TileProps) {
  const opens = expanded !== undefined;
  const cls = [
    styles.tile,
    on ? styles.on : "",
    blocked ? styles.blocked : "",
    expanded ? styles.open : "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <div class={styles.cell}>
      <button
        type="button"
        role={opens ? undefined : "switch"}
        aria-checked={opens ? undefined : on}
        aria-expanded={opens ? expanded : undefined}
        aria-controls={opens ? "strip-panel" : undefined}
        aria-label={sub ? `${title} — ${sub}` : title}
        title={title}
        data-testid={testId}
        data-on={on ? "true" : "false"}
        data-blocked={blocked ? "true" : undefined}
        aria-busy={busy ? "true" : undefined}
        class={cls}
        onClick={() => {
          if (!busy) onPress();
        }}
      >
        {blocked ? (
          <span class={styles.alert} aria-hidden="true">
            <Icon name="alert" size={14} strokeWidth={2.25} />
          </span>
        ) : null}
        <Icon name={icon} size={24} />
        <span class={styles.word}>{label}</span>
        {sub ? (
          <span class={styles.sub} data-testid={`${testId}-sub`}>
            {sub}
          </span>
        ) : null}
      </button>
      {children}
    </div>
  );
}

export function StripTiles() {
  const s = settings.value;
  const autoPatch = usePatch();
  const launch = useSetting("launchAtLogin", { kind: "toggle" });
  const wake = useSetting("wakeFromSleep", { kind: "toggle" });
  const [panel, setPanel] = useState<Panel | null>(null);
  const wrap = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void syncLaunchAtLoginFromOs();
    void refreshNotificationPermission();
  }, []);

  // `useLayoutEffect`, ikke `useEffect`: lytteren må stå på plass i samme
  // stund som panelet vises, ellers tar stripa et Esc som kom straks etter.
  useLayoutEffect(() => {
    if (!panel) return;
    // Esc lukker bare panelet (capture + preventDefault: stripa rundt lukker
    // seg ikke samtidig), og fokus går tilbake til flisa som åpnet det.
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      const opener = wrap.current?.querySelector<HTMLButtonElement>(
        `[data-testid="strip-tile-${panel}"]`,
      );
      setPanel(null);
      opener?.focus();
    };
    // Trykk utenfor flisekolonnen lukker også (uka, tannhjulet, et annet sted).
    const onDown = (e: PointerEvent): void => {
      const target = e.target as Node | null;
      if (target && wrap.current?.contains(target)) return;
      setPanel(null);
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onDown, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onDown, true);
    };
  }, [panel]);

  // Flagget er det som skrives; «lyser» gjør det først med minst én tid —
  // «Auto» på i en tom uke er en bryter som lover noe uten å ha noe å love.
  const autoFlag = s.autoRecordEnabled !== false;
  const autoOn = autoRecordOn(s);
  const needsTimes = autoFlag && !autoOn;
  const launchOn = s.launchAtLogin === true;
  const wakeOn = s.wakeFromSleep !== false;
  const notifyOn = s.notifyStart === true || s.notifyStop === true;
  const reminderNow =
    typeof s.reminderMinutes === "number" ? s.reminderMinutes : 0;
  const blocked = notifyOn && notificationPermission.value === "denied";

  const toggle = (which: Panel): void =>
    setPanel((cur) => (cur === which ? null : which));

  return (
    <div
      ref={wrap}
      class={`${styles.wrap} ${panel ? styles.wide : ""}`}
      data-panel={panel ?? undefined}
    >
      <div class={styles.grid} data-testid="strip-tiles">
        <Tile
          icon="calendar-check"
          label={t("app.strip.tile.auto")}
          title={
            needsTimes
              ? t("app.strip.autoNoTimesTitle")
              : t("app.strip.tile.autoTitle")
          }
          on={autoOn}
          busy={autoPatch.busy}
          onPress={() => void autoPatch.write({ autoRecordEnabled: !autoFlag })}
          testId="strip-tile-auto"
        >
          {needsTimes ? (
            <span
              class={styles.hint}
              data-testid="strip-auto-needs-times"
              title={t("app.strip.autoNoTimesTitle")}
            >
              {t("app.strip.autoNoTimes")}
            </span>
          ) : null}
        </Tile>
        <Tile
          icon="power"
          label={t("app.strip.tile.launch")}
          title={t("app.strip.tile.launchTitle")}
          on={launchOn}
          busy={launch.busy}
          onPress={() => launch.set(!launchOn)}
          testId="strip-tile-launch"
        />
        <Tile
          icon="moon"
          label={t("app.strip.tile.wake")}
          title={t("app.strip.tile.wakeTitle")}
          on={wakeOn}
          expanded={panel === "wake"}
          onPress={() => toggle("wake")}
          testId="strip-tile-wake"
        />
        <Tile
          icon="bell"
          label={t("app.strip.tile.notify")}
          title={t("app.strip.tile.notifyTitle")}
          on={notifyOn && !blocked}
          blocked={blocked}
          sub={
            blocked
              ? t("app.strip.notify.blockedTile")
              : notifyOn
                ? reminderLabel(reminderNow)
                : undefined
          }
          expanded={panel === "notify"}
          onPress={() => toggle("notify")}
          testId="strip-tile-notify"
        />
      </div>

      {panel ? (
        <div
          id="strip-panel"
          class={styles.panel}
          data-testid="strip-panel"
          role="region"
          aria-label={
            panel === "wake"
              ? t("app.strip.tile.wakeTitle")
              : t("app.strip.tile.notifyTitle")
          }
        >
          {panel === "wake" ? (
            <>
              <PanelSwitch
                label={t("app.strip.tile.wakeTitle")}
                checked={wakeOn}
                disabled={wake.busy}
                onChange={(next) => wake.set(next)}
                testId="strip-wake-switch"
              />
              {wakeOn ? <WakePopover /> : null}
            </>
          ) : (
            <NotifyPanel />
          )}
        </div>
      ) : null}
    </div>
  );
}

/** Bryterraden øverst i et panel: tekst til venstre, bryter til høyre. */
export function PanelSwitch({
  label,
  checked,
  disabled,
  onChange,
  testId,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
  testId: string;
}) {
  const id = `${testId}-label`;
  return (
    <div class={styles.switchRow}>
      <span id={id} class={styles.switchLabel}>
        {label}
      </span>
      <Toggle
        checked={checked}
        disabled={disabled}
        onChange={onChange}
        labelId={id}
        testId={testId}
      />
    </div>
  );
}
