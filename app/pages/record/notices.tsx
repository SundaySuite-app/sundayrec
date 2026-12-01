/**
 * Varsellinja på TA OPP: ÉN fast linje, og alt annet i et gardin.
 *
 * Linja viser det viktigste varselet kompakt (rekkefølgen står i
 * `notices-core.ts`: kvitteringen, så `role="alert"`, så resten). Finnes det
 * flere, står det en ekte knapp «+N» ved siden av — ikke en CSS-teller — som
 * åpner ALLE varslene i et høyre gardin, hvert i full form med sine knapper.
 * Ingenting er skjult for tastatur eller skjermleser: det som ikke står i
 * linja, står i gardinet.
 *
 * Mens gardinet er åpent rendres varslene bare der (ikke også i linja), så en
 * `data-testid` aldri finnes to ganger.
 */

import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";

import { t, tf, tn } from "../../i18n";
import { currentRoomMinutes } from "../../state/disk";
import { Curtain } from "../../ui/Curtain/Curtain";
import { sortNotices, type NoticeKind } from "./notices-core";
import { spanOfMinutes } from "./record-core";
import { spanText } from "./span-text";
import styles from "./RecordPage.module.css";

export interface Notice {
  key: string;
  kind: NoticeKind;
  /** `compact` i linja, full i gardinet. */
  render: (compact: boolean) => ComponentChildren;
}

export function NoticeLine({
  notices,
  idle = null,
}: {
  notices: readonly Notice[];
  /** Står i linja når det ikke finnes noe varsel (rolig klarstatus). */
  idle?: ComponentChildren;
}) {
  const [open, setOpen] = useState(false);
  const sorted = sortNotices(notices);
  const first = sorted[0];
  const more = sorted.length - 1;

  // Ett igjen (eller ingen) ⇒ ingenting å åpne.
  useEffect(() => {
    if (open && more < 1) setOpen(false);
  }, [open, more]);

  return (
    <>
      <div data-testid="record-notices" class={styles.notices}>
        {first && !open ? (
          <div key={first.key} class={styles.noticeItem}>
            {first.render(true)}
          </div>
        ) : null}
        {!first ? idle : null}
        {more > 0 ? (
          <button
            type="button"
            data-testid="record-notices-more"
            class={styles.noticeMore}
            aria-label={tn("app.banner.more", more)}
            title={tn("app.banner.more", more)}
            aria-haspopup="dialog"
            aria-expanded={open}
            onClick={() => setOpen(true)}
          >
            +{more}
          </button>
        ) : null}
      </div>
      <Curtain
        side="right"
        testId="notices-curtain"
        open={open}
        onClose={() => setOpen(false)}
        title={t("app.banner.moreTitle")}
        icon="bell"
        returnFocus={() =>
          document.querySelector<HTMLElement>(
            '[data-testid="record-notices"] button',
          )
        }
      >
        {open ? (
          <div class={styles.noticeList}>
            {sorted.map((n) => (
              <div key={n.key}>{n.render(false)}</div>
            ))}
          </div>
        ) : null}
      </Curtain>
    </>
  );
}

/**
 * Den rolige klarstatusen i varsellinja når ingen varsler står ute: linja er
 * aldri et tomt hull, og den sier det eneste som betyr noe før start — at
 * appen er klar, og hvor lenge det er plass til å ta opp.
 */
/** Over et døgn er «plass til 2170 t» bare støy: da sier vi «god plass». */
const PLENTY_OF_ROOM_MINUTES = 24 * 60;

export function IdleStatus() {
  const room = currentRoomMinutes();
  return (
    <p data-testid="record-idle-status" class={styles.idleStatus}>
      <span class={styles.idleDot} aria-hidden="true" />
      <span>
        {room === null
          ? t("app.record.idleReady")
          : room >= PLENTY_OF_ROOM_MINUTES
            ? t("app.record.idleReadyPlenty")
            : tf("app.record.idleReadyRoom", {
                span: spanText(spanOfMinutes(room)),
              })}
      </span>
    </p>
  );
}
