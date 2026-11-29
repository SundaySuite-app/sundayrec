/**
 * Planhelse — den lille prikken på ukestripa og arket bak den
 * (planlegger-tillit fase B).
 *
 * Grønn: alt er klart for neste opptak. Gul: noe må rettes. Trykk på prikken og
 * du får ÉN linje per problem med ÉN knapp som retter det («Slå på varsler»,
 * «Registrer vekking», «Start med maskinen» …), «Test planen», og loggen over de
 * siste 20 planlagte opptakene.
 *
 * Fasiten er bakendens (`scheduler_status.health`, avledet av en ren funksjon
 * i `sundayrec_core::plan_report`); dette er bare ordene og knappene. Ingen
 * grønn prikk uten en rapport, og ingen prikk uten plan (`dotTone`).
 *
 * Arket er en popover som `StripTiles` sin `PopCorner`: `position: fixed`, over
 * knappen, fordi stripa klipper innholdet sitt. Prikken er syskenet til
 * stripas topp-knapp og ikke et barn av den (en knapp i en knapp er ikke HTML).
 */

import type { HealthFix } from "@legacy/bindings/HealthFix";
import type { HealthItem } from "@legacy/bindings/HealthItem";
import type { TakeLogEntry } from "@legacy/bindings/TakeLogEntry";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

import { locale, t, tDyn, tf } from "../../i18n";
import { navigate } from "../../router/router";
import { usePatch } from "../../settings/use-patch";
import { refreshWakeAfterReschedule } from "../../state/next-recording";
import {
  planHealth,
  refreshPlanHealth,
  refreshTakeLog,
  takeLog,
  testReceipt,
} from "../../state/plan-health";
import { Button } from "../../ui/Button/Button";
import { Icon } from "../../ui/Icon/Icon";
import { toast } from "../../ui/toast";
import {
  detailOf,
  dotTone,
  outcomeIsBad,
  receiptWords,
  refusalKey,
  type ReceiptWords,
} from "./plan-health-core";
import styles from "./PlanHealth.module.css";

/** Prikken. `planOn` = stripas «Auto på OG minst én tid». */
export function PlanHealthDot({ planOn }: { planOn: boolean }) {
  const report = planHealth.value;
  const tone = dotTone(report, planOn);
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement | null>(null);
  const holder = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState({ right: 8, bottom: 0, max: 520 });

  useLayoutEffect(() => {
    if (!open || !btn.current) return;
    const r = btn.current.getBoundingClientRect();
    setPos({
      right: Math.max(8, window.innerWidth - r.right),
      bottom: window.innerHeight - r.top + 8,
      max: Math.max(220, r.top - 16),
    });
  }, [open]);

  // Arket åpnes: les enhet, kamera og disk på nytt (mellomlageret er for pollen).
  useEffect(() => {
    if (!open) return;
    void refreshPlanHealth(true);
    void refreshTakeLog();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setOpen(false);
      btn.current?.focus();
    };
    const onDown = (e: PointerEvent): void => {
      const target = e.target as Node | null;
      if (
        target &&
        (holder.current?.contains(target) || btn.current?.contains(target))
      ) {
        return;
      }
      setOpen(false);
    };
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onDown, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onDown, true);
    };
  }, [open]);

  if (tone === "none") return null;
  const label =
    tone === "ok"
      ? t("app.strip.health.dotOk")
      : t("app.strip.health.dotProblem");

  return (
    <>
      <button
        ref={btn}
        type="button"
        class={styles.dotBtn}
        data-testid="plan-health-dot"
        data-tone={tone}
        aria-label={label}
        title={label}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <span class={styles.dot} aria-hidden="true" />
      </button>
      {open ? (
        <div
          ref={holder}
          class={styles.holder}
          style={{
            right: `${pos.right}px`,
            bottom: `${pos.bottom}px`,
            maxHeight: `${pos.max}px`,
          }}
        >
          <PlanHealthSheet onClose={() => setOpen(false)} />
        </div>
      ) : null}
    </>
  );
}

function PlanHealthSheet({ onClose }: { onClose: () => void }) {
  const report = planHealth.value;
  const items = report?.items ?? [];
  const patch = usePatch();
  const [busyFix, setBusyFix] = useState<HealthFix | null>(null);

  async function runFix(fix: HealthFix): Promise<void> {
    if (busyFix) return;
    setBusyFix(fix);
    let ok = true;
    try {
      switch (fix) {
        case "open_notification_settings":
          ok = await window.api.notificationOpenSettings();
          break;
        case "register_wake": {
          const r = await window.api.wakeReschedule();
          ok = r.ok;
          if (r.ok) await refreshWakeAfterReschedule();
          break;
        }
        case "enable_autostart":
          ok = await patch.write({ launchAtLogin: true });
          break;
        case "fix_wake_timers":
          ok = (await window.api.wakeFixTimers()).ok;
          break;
        case "open_source":
          navigate("record", { panel: "source" });
          onClose();
          break;
        case "open_folder":
          navigate("record", { panel: "source-more", anchor: "folder" });
          onClose();
          break;
      }
    } catch (err) {
      console.warn("[plan-health] fix failed:", fix, err);
      ok = false;
    } finally {
      setBusyFix(null);
    }
    if (!ok) toast("error", t("app.strip.health.fixFailed"));
    await refreshPlanHealth(true);
  }

  return (
    <div
      class={styles.sheet}
      role="dialog"
      aria-label={t("app.strip.health.title")}
      data-testid="plan-health-sheet"
    >
      <h3 class={styles.title}>{t("app.strip.health.title")}</h3>

      {items.length === 0 ? (
        <p class={styles.ok} data-testid="plan-health-ok">
          <Icon name="check" size={16} strokeWidth={3} />
          {t("app.strip.health.ok")}
        </p>
      ) : (
        <ul class={styles.problems} data-testid="plan-health-problems">
          {items.map((item) => (
            <ProblemRow
              key={item.code}
              item={item}
              busy={busyFix === item.fix}
              onFix={runFix}
            />
          ))}
        </ul>
      )}

      <TestSection />
      <TakeLogSection />
    </div>
  );
}

function ProblemRow({
  item,
  busy,
  onFix,
}: {
  item: HealthItem;
  busy: boolean;
  onFix: (fix: HealthFix) => Promise<void>;
}) {
  const fix = item.fix;
  return (
    <li
      class={styles.problem}
      data-testid={`plan-health-item-${item.code}`}
      data-severity={item.severity}
    >
      <span class={styles.problemText}>
        {tDyn("app.strip.health.problem", item.code)}
      </span>
      {fix ? (
        <Button
          variant="secondary"
          busy={busy}
          testId={`plan-health-fix-${fix}`}
          onClick={() => void onFix(fix)}
        >
          {tDyn("app.strip.health.fix", fix)}
        </Button>
      ) : null}
    </li>
  );
}

function clock(iso: string): string {
  return new Date(iso).toLocaleTimeString(locale.value, {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function TestSection() {
  const testAt = planHealth.value?.testAt ?? null;
  const receipt = testReceipt.value;
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);

  async function start(): Promise<void> {
    if (busy) return;
    setBusy(true);
    setRefused(null);
    testReceipt.value = null;
    try {
      const r = await window.api.planTestStart();
      if (!r.ok) setRefused(refusalKey(r.reason));
    } catch (err) {
      console.warn("[plan-health] plan_test_start failed:", err);
      setRefused(refusalKey(null));
    } finally {
      setBusy(false);
      await refreshPlanHealth();
    }
  }

  async function cancel(): Promise<void> {
    if (busy) return;
    setBusy(true);
    try {
      await window.api.planTestCancel();
    } finally {
      setBusy(false);
      await refreshPlanHealth();
    }
  }

  const words = receipt ? receiptWords(receipt) : null;

  return (
    <section class={styles.section}>
      {testAt ? (
        <div class={styles.row}>
          <span class={styles.note} data-testid="plan-health-test-planned">
            {tf("app.strip.health.test.planned", { time: clock(testAt) })}
          </span>
          <Button
            variant="ghost"
            busy={busy}
            testId="plan-health-test-cancel"
            onClick={() => void cancel()}
          >
            {t("app.strip.health.test.cancel")}
          </Button>
        </div>
      ) : (
        <>
          <Button
            variant="secondary"
            busy={busy}
            testId="plan-health-test"
            onClick={() => void start()}
          >
            {t("app.strip.health.test.button")}
          </Button>
          <p class={styles.note}>{t("app.strip.health.test.hint")}</p>
        </>
      )}
      {refused ? (
        <p
          class={styles.refused}
          role="status"
          data-testid="plan-health-test-refused"
        >
          {tDyn("app.strip.health.test", refused)}
        </p>
      ) : null}
      {words ? (
        <p
          class={`${styles.receipt} ${words.ok ? styles.receiptOk : styles.receiptBad}`}
          role="status"
          data-testid="plan-health-receipt"
          data-ok={words.ok ? "true" : "false"}
        >
          {receiptText(words)}
        </p>
      ) : null}
    </section>
  );
}

/** Kvitteringssetningen — literale nøkler, så nøkkelgaten ser dem. */
function receiptText(w: ReceiptWords): string {
  switch (w.key) {
    case "receiptOk":
      return tf("app.strip.health.test.receiptOk", w.vars);
    case "receiptSilent":
      return tf("app.strip.health.test.receiptSilent", w.vars);
    case "receiptNotGrowing":
      return tf("app.strip.health.test.receiptNotGrowing", w.vars);
    case "receiptUnconfirmed":
      return tf("app.strip.health.test.receiptUnconfirmed", w.vars);
    case "receiptNoStart":
      return tf("app.strip.health.test.receiptNoStart", w.vars);
  }
}

function logLine(entry: TakeLogEntry): string {
  const when = new Date(entry.scheduledAt).toLocaleString(locale.value, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
  const word = tDyn("app.strip.health.log.outcome", entry.outcome);
  const d = detailOf(entry.detail);
  const why =
    d?.kind === "why"
      ? ` (${tDyn("app.strip.health.log.why", d.code)})`
      : d?.kind === "text"
        ? ` (${d.text})`
        : "";
  return `${when} — ${word}${why}`;
}

function TakeLogSection() {
  const log = takeLog.value;
  return (
    <section class={styles.section}>
      <h4 class={styles.logTitle}>{t("app.strip.health.log.title")}</h4>
      {log && log.length > 0 ? (
        <ul class={styles.log} data-testid="plan-health-log">
          {log.map((entry) => (
            <li
              key={entry.id}
              data-outcome={entry.outcome}
              data-bad={outcomeIsBad(entry.outcome) ? "true" : "false"}
              class={outcomeIsBad(entry.outcome) ? styles.logBad : undefined}
            >
              {logLine(entry)}
            </li>
          ))}
        </ul>
      ) : (
        <p class={styles.note} data-testid="plan-health-log-empty">
          {t("app.strip.health.log.empty")}
        </p>
      )}
    </section>
  );
}
