/**
 * Varselrekkefølgen på TA OPP — ren logikk.
 *
 * Varsellinja viser ÉN ting, så rekkefølgen er hele avgjørelsen: kvitteringen
 * («Opptaket er lagret», som tar fokus og har knappene man trenger) først, så
 * alt som er `role="alert"` (noe er tapt), så resten. Stabil innen hver gruppe.
 */

export type NoticeKind = "done" | "alert" | "other";

export interface NoticeMeta {
  key: string;
  kind: NoticeKind;
}

const RANK: Record<NoticeKind, number> = { done: 0, alert: 1, other: 2 };

/** Stabil sortering etter viktighet; endrer ikke inndata. */
export function sortNotices<T extends NoticeMeta>(list: readonly T[]): T[] {
  return list
    .map((n, i) => ({ n, i }))
    .sort((a, b) => RANK[a.n.kind] - RANK[b.n.kind] || a.i - b.i)
    .map((x) => x.n);
}
