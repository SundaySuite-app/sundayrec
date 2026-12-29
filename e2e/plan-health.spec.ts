import { expect, test, type Page } from "@playwright/test";

import { emitEvent, spyEvents } from "./events";
import { boot, BOOT_FIXTURES, fn, SETTLED_SETTINGS, VOID } from "./harness";

// Planhelse (planlegger-tillit fase B): prikken på ukestripa, arket med én linje
// per problem og én knapp som retter det, «Test planen» med kvittering, og
// loggen over de siste planlagte opptakene.
//
// Fasiten (HVA som er galt) er bakendens og testet i Rust
// (`sundayrec_core::plan_report`); det denne filen beviser er SKJØTEN: at
// rapporten blir en prikk, at hver knapp kaller den kommandoen den skal, og at
// kvitteringen fra en hendelse havner i arket.

test.use({ viewport: { width: 1280, height: 860 } });

const SUNDAY = { days: [6], start: "11:00", stop: "12:30", max: null };

const WITH_PLAN = {
  ...SETTLED_SETTINGS,
  autoRecordEnabled: true,
  launchAtLogin: false,
  wakeFromSleep: true,
  notifyStart: false,
  notifyStop: false,
  reminderMinutes: 0,
  slots: [SUNDAY],
};

type Item = { code: string; severity: "warn" | "error"; fix: string | null };

function report(items: Item[], extra: Record<string, unknown> = {}) {
  return {
    items,
    lastTake: null,
    wakeArmed: true,
    wakeValidUntil: null,
    autostart: "registered",
    notifications: "granted",
    freeBytes: null,
    neededBytes: null,
    devicePresent: true,
    cameraPresent: null,
    wakeTimersAllowed: null,
    testAt: null,
    ...extra,
  };
}

const NOTIFICATIONS_OFF: Item = {
  code: "notifications_off",
  severity: "warn",
  fix: "open_notification_settings",
};
const WAKE_NOT_ARMED: Item = {
  code: "wake_not_armed",
  severity: "error",
  fix: "register_wake",
};

/**
 * Boot med en rapport bakenden «svarer» med. Rapporten og kallene bor på
 * `window` så en spec kan bytte den og lese hva knappene kalte.
 */
async function bootHealth(
  page: Page,
  health: ReturnType<typeof report>,
  log: unknown[] = [],
  settings: Record<string, unknown> = WITH_PLAN,
) {
  await spyEvents(page);
  await page.addInitScript((h) => {
    const w = window as unknown as Record<string, unknown>;
    w.__health = h;
    w.__calls = [];
  }, health);
  await boot(page, {
    fixtures: {
      ...BOOT_FIXTURES,
      scheduler_status: fn(
        `() => ({ next: "2099-01-04T11:00:00", upcoming: [], health: window.__health })`,
      ),
      plan_take_log: log,
      notification_permission: "denied",
      notification_open_settings: fn(
        `() => { window.__calls.push("notification_open_settings"); }`,
      ),
      wake_reschedule: fn(
        `() => { window.__calls.push("wake_reschedule"); return { ok: true, count: 1, nextWake: null, reason: null, message: null, idleReason: null }; }`,
      ),
      wake_verify: {
        expectedWakes: ["2099-01-04T10:50:00"],
        observedWakes: [],
        hasMismatch: false,
        onBattery: null,
        standbyEnabled: null,
        armed: true,
      },
      plan_test_start: fn(
        `() => { window.__calls.push("plan_test_start"); return window.__testAnswer || { ok: true, startAt: "2099-01-04T11:02:00", reason: null }; }`,
      ),
      plan_test_cancel: fn(
        `() => { window.__calls.push("plan_test_cancel"); return true; }`,
      ),
      set_launch_at_login: VOID,
    },
    settings,
    goto: "record",
  });
}

const calls = (page: Page): Promise<string[]> =>
  page.evaluate(() =>
    (window as unknown as { __calls: string[] }).__calls.slice(),
  );

test("grønn prikk når alt er klart, og arket sier det", async ({ page }) => {
  await bootHealth(page, report([]));
  const dot = page.getByTestId("plan-health-dot");
  await expect(dot).toHaveAttribute("data-tone", "ok");
  await dot.click();
  await expect(page.getByTestId("plan-health-sheet")).toBeVisible();
  await expect(page.getByTestId("plan-health-ok")).toBeVisible();
  await expect(page.getByTestId("plan-health-problems")).toHaveCount(0);
});

test("gul prikk med én linje og én knapp per problem; «Slå på varsler» åpner systeminnstillingene", async ({
  page,
}) => {
  await bootHealth(page, report([NOTIFICATIONS_OFF, WAKE_NOT_ARMED]));
  const dot = page.getByTestId("plan-health-dot");
  await expect(dot).toHaveAttribute("data-tone", "problem");
  await dot.click();

  const problems = page.getByTestId("plan-health-problems");
  await expect(problems.locator("li")).toHaveCount(2);
  await expect(
    page.getByTestId("plan-health-item-wake_not_armed"),
  ).toContainText("våkne");

  await page.getByTestId("plan-health-fix-open_notification_settings").click();
  await expect.poll(() => calls(page)).toContain("notification_open_settings");
});

test("«Registrer vekking» kaller wake_reschedule, og prikken følger den friske rapporten", async ({
  page,
}) => {
  await bootHealth(page, report([WAKE_NOT_ARMED]));
  await page.getByTestId("plan-health-dot").click();
  // Etter registreringen svarer bakenden grønt.
  await page.evaluate(() => {
    (window as unknown as { __health: unknown }).__health = {
      items: [],
      lastTake: null,
      wakeArmed: true,
      wakeValidUntil: null,
      autostart: "registered",
      notifications: "granted",
      freeBytes: null,
      neededBytes: null,
      devicePresent: true,
      cameraPresent: null,
      wakeTimersAllowed: null,
      testAt: null,
    };
  });
  await page.getByTestId("plan-health-fix-register_wake").click();
  await expect.poll(() => calls(page)).toContain("wake_reschedule");
  await expect(page.getByTestId("plan-health-ok")).toBeVisible();
  await expect(page.getByTestId("plan-health-dot")).toHaveAttribute(
    "data-tone",
    "ok",
  );
});

test("banneret ber om å slå på systemvarsler, og kan lukkes", async ({
  page,
}) => {
  await bootHealth(page, report([NOTIFICATIONS_OFF]));
  const banner = page.getByTestId("banner-notify-off");
  await expect(banner).toBeVisible();
  await page.getByTestId("banner-notify-off-open").click();
  await expect.poll(() => calls(page)).toContain("notification_open_settings");
  await banner.getByRole("button", { name: /lukk|dismiss/i }).click();
  await expect(banner).toHaveCount(0);
});

test("ingen banner og ingen prikk uten plan", async ({ page }) => {
  await bootHealth(page, report([NOTIFICATIONS_OFF]), [], {
    ...WITH_PLAN,
    autoRecordEnabled: false,
  });
  await expect(page.getByTestId("record-next-auto-when")).toBeVisible();
  await expect(page.getByTestId("plan-health-dot")).toHaveCount(0);
});

test("«Test planen» planlegger testen og viser kvitteringen når den kommer", async ({
  page,
}) => {
  await bootHealth(page, report([]));
  await page.getByTestId("plan-health-dot").click();
  await page.getByTestId("plan-health-test").click();
  await expect.poll(() => calls(page)).toContain("plan_test_start");

  // Bakenden melder at testen er planlagt (prikkens rapport bærer `testAt`).
  await page.evaluate(() => {
    const w = window as unknown as { __health: Record<string, unknown> };
    w.__health = { ...w.__health, testAt: "2099-01-04T11:02:00" };
  });
  await emitEvent(page, "plan://health");
  await expect(page.getByTestId("plan-health-test-planned")).toBeVisible();

  await emitEvent(page, "plan://test-receipt", {
    ok: true,
    startedAt: "11:02:00",
    seconds: 60,
    sound: "ok",
    detail: null,
  });
  const receipt = page.getByTestId("plan-health-receipt");
  await expect(receipt).toHaveAttribute("data-ok", "true");
  await expect(receipt).toHaveText("Startet 11:02:00, 60 s, lyd OK");
});

test("en rød kvittering sier hva som var galt", async ({ page }) => {
  await bootHealth(page, report([]));
  await page.getByTestId("plan-health-dot").click();
  await emitEvent(page, "plan://test-receipt", {
    ok: false,
    startedAt: "11:02:00",
    seconds: 60,
    sound: "silent",
    detail: null,
  });
  const receipt = page.getByTestId("plan-health-receipt");
  await expect(receipt).toHaveAttribute("data-ok", "false");
  await expect(receipt).toContainText("ingen lyd");
});

test("en avvist test sier hvorfor", async ({ page }) => {
  await bootHealth(page, report([]));
  await page.evaluate(() => {
    (window as unknown as { __testAnswer: unknown }).__testAnswer = {
      ok: false,
      startAt: null,
      reason: "take_near",
    };
  });
  await page.getByTestId("plan-health-dot").click();
  await page.getByTestId("plan-health-test").click();
  await expect(page.getByTestId("plan-health-test-refused")).toContainText(
    "for nær",
  );
});

test("loggen viser utfall og grunn for de siste opptakene", async ({
  page,
}) => {
  await bootHealth(page, report([]), [
    {
      id: "a",
      ts: 3,
      scheduledAt: "2026-11-22T11:00:00",
      outcome: "missed",
      detail: "asleep",
    },
    {
      id: "b",
      ts: 2,
      scheduledAt: "2026-11-15T11:00:00",
      outcome: "retried",
      detail: null,
    },
    {
      id: "c",
      ts: 1,
      scheduledAt: "2026-11-08T11:00:00",
      outcome: "started",
      detail: null,
    },
  ]);
  await page.getByTestId("plan-health-dot").click();
  const log = page.getByTestId("plan-health-log");
  await expect(log.locator("li")).toHaveCount(3);
  await expect(log.locator("li").first()).toContainText("Gikk glipp av");
  await expect(log.locator("li").first()).toContainText("maskinen sov");
  await expect(log.locator("li").first()).toHaveAttribute("data-bad", "true");
  await expect(log.locator("li").nth(1)).toContainText("nytt forsøk");
});
