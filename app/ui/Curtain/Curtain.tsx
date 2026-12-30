/**
 * Curtain — gardinet («Låst skjerm»). Sidene står fast; det sekundære bor i
 * gardiner som glir inn over skjermflaten.
 *
 *   `side="right"`   440 px, full høyde: topp (tittel + lukk), kropp som ruller,
 *                    valgfri fast bunn (`footer`).
 *   `side="bottom"`  avrundet topp, håndtak, høyde fra `height` (standard 78 %).
 *
 * Gardinet dekker FLATEN mellom toppfeltet og bunnlinja — aldri dem selv:
 * laget er `position: fixed` mellom `--topbar-h` og `--bottombar-h`, så statuslinja
 * og fanene står alltid der de står.
 *
 * Ark-kontrakten kommer fra `useSheetBehavior` (fokus inn/ut, Esc, Tab fanges).
 * Bare ett gardin om gangen: `claimCurtain` lukker det forrige.
 * Alltid i treet (`inert` + `aria-hidden` når lukket) slik at glidet går begge veier;
 * innholdet står bare i treet mens gardinet er åpent (og glir ut).
 */

import type { ComponentChildren } from "preact";
import { useId, useLayoutEffect, useRef, useState } from "preact/hooks";

import { t } from "../../i18n";
import { Icon, type IconName } from "../Icon/Icon";
import { activeDialog } from "../dialog";
import { useSheetBehavior } from "../sheet-behavior";
import { claimCurtain, releaseCurtain } from "./curtain-core";
import styles from "./Curtain.module.css";

export interface CurtainProps {
  side: "right" | "bottom";
  open: boolean;
  onClose: () => void;
  title: string;
  /** Id på et eksternt element som navngir dialogen; ellers brukes `title`. */
  labelledBy?: string;
  icon?: IconName;
  /** Fast bunn (høyre gardin). */
  footer?: ComponentChildren;
  /** Høyde på bunngardinet, en CSS-verdi. Standard 78 %. */
  height?: string;
  /** Kroppen ruller ikke selv: innholdet fyller den og eier rullingen. */
  fill?: boolean;
  /** data-testid på gardinet. Lukk-knapp og slør: `<id>-close`/`<id>-scrim`,
   *  om ikke `closeTestId`/`scrimTestId` sier noe annet. */
  testId?: string;
  closeTestId?: string;
  scrimTestId?: string;
  /** Hvor fokus lander når gardinet lukkes, om det ikke er det som åpnet det. */
  returnFocus?: () => HTMLElement | null;
  /** Noe annet enn en dialog (den er alltid dekket) eier Esc akkurat nå. */
  escapeBlocked?: () => boolean;
  children?: ComponentChildren;
}

const UNMOUNT_MS = 450;

export function Curtain({
  side,
  open,
  onClose,
  title,
  labelledBy,
  icon,
  footer,
  height,
  fill,
  testId = "curtain",
  closeTestId = `${testId}-close`,
  scrimTestId = `${testId}-scrim`,
  returnFocus,
  escapeBlocked,
  children,
}: CurtainProps) {
  const id = useId();
  const [mounted, setMounted] = useState(open);
  const sheet = useRef<HTMLElement | null>(null);
  const closeBtn = useRef<HTMLButtonElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  // Samme fase som `useSheetBehavior`: når ett gardin avløser et annet, må plassen
  // være tatt før det gamle spør om fokus skal tilbake til siden.
  useLayoutEffect(() => {
    if (open) {
      setMounted(true);
      claimCurtain(id, () => onCloseRef.current());
      return () => releaseCurtain(id);
    }
    const timer = setTimeout(() => setMounted(false), UNMOUNT_MS);
    return () => clearTimeout(timer);
  }, [open]);

  useSheetBehavior({
    open,
    onClose,
    sheet,
    initialFocus: closeBtn,
    // En bekreftelsesdialog over gardinet eier Esc, alltid.
    escapeBlocked: () =>
      activeDialog.peek() !== null || (escapeBlocked?.() ?? false),
    returnFocus,
  });

  const titleId = labelledBy ?? `${id}-title`;
  return (
    <div
      class={`${styles.layer} ${open ? styles.layerOpen : ""}`}
      data-curtain-layer
    >
      {open ? (
        <button
          type="button"
          data-testid={scrimTestId}
          aria-label={t("app.sheet.close")}
          tabIndex={-1}
          class={styles.scrim}
          onClick={onClose}
        />
      ) : null}
      <section
        ref={sheet}
        data-testid={testId}
        data-curtain={side}
        data-open={open ? "true" : "false"}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-hidden={open ? undefined : "true"}
        inert={!open}
        style={side === "bottom" && height ? { height } : undefined}
        class={`${styles.sheet} ${side === "right" ? styles.right : styles.bottom} ${open ? styles.open : ""}`}
      >
        {side === "bottom" ? (
          <span class={styles.handle} aria-hidden="true" />
        ) : null}
        <header class={styles.head}>
          <span class={styles.title}>
            {icon ? <Icon name={icon} size={20} /> : null}
            <h2 id={labelledBy ? undefined : titleId} class={styles.titleText}>
              {title}
            </h2>
          </span>
          <button
            ref={closeBtn}
            type="button"
            data-testid={closeTestId}
            aria-label={t("app.sheet.close")}
            title={t("app.sheet.close")}
            class={styles.close}
            onClick={onClose}
          >
            <Icon name="x" size={20} strokeWidth={2} />
          </button>
        </header>
        <div class={`${styles.body} ${fill ? styles.fill : ""}`}>
          {mounted ? children : null}
        </div>
        {footer ? <footer class={styles.footer}>{footer}</footer> : null}
      </section>
    </div>
  );
}
