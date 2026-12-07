/**
 * Varsel-panelet under flisene i ukestripa.
 *
 * Tre ting, i den rekkefølgen man trenger dem:
 *   1. Bryteren (`notifyStart` + `notifyStop`, én bryter, to nøkler).
 *   2. Påminnelsen før opptak (`reminderMinutes`) som seks valg man ser alle av.
 *   3. Systemlinja: ✓ når OS-et sier ja, ! «Blokkert» + snarvei til
 *      systeminnstillingene når det sier nei. Kan ikke OS-et leses (`"unknown"`,
 *      som på macOS før første spørsmål), står ingenting — testvarselet er
 *      svaret.
 *
 * Testvarselet spør tilbake «Kom det?». «Ja» huskes på DENNE maskinen
 * (`localStorage`, samme som lydbølgene i biblioteket: et hint, ikke en sannhet —
 * tillatelsen kan trekkes senere, og da er det OS-ets «nei» som vises). «Nei»
 * gir én setning og snarveien til systeminnstillingene.
 */

import { useState } from "preact/hooks";

import { t, tf } from "../../i18n";
import { usePatch } from "../../settings/use-patch";
import { useSetting } from "../../settings/use-setting";
import {
  notificationPermission,
  sendTestNotification,
} from "../../state/notification-permission";
import { settings } from "../../state/settings";
import { Button } from "../../ui/Button/Button";
import { Icon } from "../../ui/Icon/Icon";
import { toast } from "../../ui/toast";
import { PanelSwitch, REMINDER_CHOICES, reminderLabel } from "./StripTiles";
import styles from "./StripTiles.module.css";

const CONFIRMED_KEY = "sundayrec.notifyTestConfirmed";

function readConfirmed(): boolean {
  try {
    return localStorage.getItem(CONFIRMED_KEY) === "1";
  } catch {
    return false;
  }
}

function writeConfirmed(yes: boolean): void {
  try {
    if (yes) localStorage.setItem(CONFIRMED_KEY, "1");
    else localStorage.removeItem(CONFIRMED_KEY);
  } catch {
    // Et hint som ikke kan lagres er bare et hint som ikke huskes.
  }
}

type Test = "idle" | "asking" | "no" | "sentDenied" | "failed";

export function NotifyPanel() {
  const s = settings.value;
  const patch = usePatch();
  const reminder = useSetting("reminderMinutes", { kind: "select" });
  const permission = notificationPermission.value;
  const [busy, setBusy] = useState(false);
  const [test, setTest] = useState<Test>("idle");
  const [confirmed, setConfirmed] = useState(readConfirmed);

  const on = s.notifyStart === true || s.notifyStop === true;
  const reminderNow =
    typeof s.reminderMinutes === "number" ? s.reminderMinutes : 0;

  async function setOn(next: boolean): Promise<void> {
    const saved = await patch.write({ notifyStart: next, notifyStop: next });
    if (!saved || !next) return;
    // Slått PÅ: er maskinen aldri spurt, kommer OS-dialogen nå — ikke midt i
    // første feilvarsel. Svaret vises i systemlinja under.
    try {
      notificationPermission.value =
        await window.api.notificationRequestPermission();
    } catch (err) {
      console.warn("[strip] notification permission:", err);
    }
  }

  async function sendTest(): Promise<void> {
    if (busy) return;
    setBusy(true);
    try {
      const result = await sendTestNotification(window.api);
      if (!result.sent) setTest("failed");
      else if (result.permission === "denied") setTest("sentDenied");
      else setTest("asking");
    } catch (err) {
      console.warn("[strip] testvarsel:", err);
      setTest("failed");
    } finally {
      setBusy(false);
    }
  }

  function answer(yes: boolean): void {
    writeConfirmed(yes);
    setConfirmed(yes);
    setTest(yes ? "idle" : "no");
  }

  async function openSystemSettings(): Promise<void> {
    if (!(await window.api.notificationOpenSettings())) {
      toast("error", t("app.setup.notify.openSettingsFailed"));
    }
  }

  const denied = permission === "denied";
  const settingsButton = (
    <Button
      variant={denied ? "primary" : "secondary"}
      testId="strip-notify-pop-open-settings"
      onClick={() => void openSystemSettings()}
    >
      {t("app.setup.notify.openSettings")}
    </Button>
  );

  return (
    <div class={styles.panelBody} data-testid="strip-notify-pop">
      <PanelSwitch
        label={t("app.strip.tile.notifyTitle")}
        checked={on}
        disabled={patch.busy}
        onChange={(next) => void setOn(next)}
        testId="strip-notify-switch"
      />

      {on ? (
        <>
          <div
            role="radiogroup"
            aria-label={t("app.strip.notify.when")}
            class={styles.choices}
            data-testid="strip-notify-when"
          >
            {REMINDER_CHOICES.map((n) => {
              const picked = n === reminderNow;
              return (
                <button
                  key={n}
                  type="button"
                  role="radio"
                  aria-checked={picked ? "true" : "false"}
                  title={reminderLabel(n)}
                  disabled={reminder.busy}
                  data-testid={`strip-notify-when-${n}`}
                  class={`${styles.choice} ${picked ? styles.picked : ""}`}
                  onClick={() => reminder.set(n)}
                >
                  {n === 0
                    ? t("app.strip.noReminder")
                    : tf("app.strip.notify.minShort", { n })}
                </button>
              );
            })}
          </div>

          {denied || permission === "granted" || confirmed ? (
            <p
              class={`${styles.system} ${denied ? styles.systemBad : styles.systemOk}`}
              data-testid="strip-notify-status"
              data-permission={permission ?? "unknown"}
            >
              <Icon name={denied ? "alert" : "check"} size={14} />
              <span>
                {denied
                  ? t("app.strip.notify.blocked")
                  : confirmed
                    ? t("app.strip.notify.confirmed")
                    : t("app.strip.notify.granted")}
              </span>
            </p>
          ) : null}
          {denied ? settingsButton : null}

          {test === "asking" ? (
            <div
              class={styles.ask}
              role="group"
              aria-labelledby="strip-notify-ask"
              data-testid="strip-notify-confirm"
            >
              <span id="strip-notify-ask">
                {t("app.strip.notify.didItArrive")}
              </span>
              <Button
                variant="secondary"
                testId="strip-notify-yes"
                onClick={() => answer(true)}
              >
                {t("app.strip.notify.yes")}
              </Button>
              <Button
                variant="ghost"
                testId="strip-notify-no"
                onClick={() => answer(false)}
              >
                {t("app.strip.notify.no")}
              </Button>
            </div>
          ) : (
            <Button
              variant="ghost"
              busy={busy}
              testId="strip-notify-test"
              onClick={() => void sendTest()}
            >
              {t("app.setup.notify.sendTest")}
            </Button>
          )}

          {test === "no" || test === "sentDenied" || test === "failed" ? (
            <p
              class={styles.note}
              role="status"
              data-testid="strip-notify-test-word"
            >
              {test === "no"
                ? t("app.strip.notify.noHelp")
                : test === "sentDenied"
                  ? t("app.setup.notify.testSentDenied")
                  : t("app.setup.notify.testFailed")}
            </p>
          ) : null}
          {test === "no" && !denied ? settingsButton : null}
        </>
      ) : null}
    </div>
  );
}
