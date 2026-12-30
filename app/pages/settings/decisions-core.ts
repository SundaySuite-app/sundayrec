/**
 * Hva innstillingene svarer på spørsmålene om lyd: kanalparet og kvaliteten.
 *
 * Ren fil: ingen i18n, ingen DOM. Den svarer med data, og kallstedet oversetter.
 */

import type { Settings } from "../../state/settings";

/** De tre kvalitetskortene. Alt annet er «egendefinert». */
export type QualityId = "mp3" | "flac" | "wav";

/** Kanalparet en flerkanals enhet tar opp fra. 1-indeksert — brukeren teller
 *  fra 1, miksebordet er merket fra 1, og bare koden teller fra 0. */
export interface ChannelPair {
  l: number;
  r: number;
}

/** Kanalparet som er lagret for denne enheten, 1-indeksert. `null` = ingen. */
export function channelPairFor(
  settings: Settings,
  deviceId: string,
): ChannelPair | null {
  const stored = settings.deviceChannels?.[deviceId];
  if (!stored) return null;
  const l = stored.channelL;
  const r = stored.channelR;
  if (!Number.isFinite(l) || !Number.isFinite(r)) return null;
  return { l: l + 1, r: r + 1 };
}

/**
 * Kanalparene en enhet med `count` kanaler tilbyr: 1–2, 3–4, … Verdien er den
 * 0-indekserte VENSTRE kanalen, som er slik `deviceChannels` lagrer den.
 *
 * Par og ikke enkeltkanaler, fordi lyd kommer i par ut av et miksebord — og
 * den som velger «15» og «16» hver for seg kan velge «15» og «3». En odde
 * siste kanal faller ut med vilje: den har ingen partner å være høyre til.
 */
export function channelPairs(count: number): number[] {
  const pairs: number[] = [];
  for (let i = 0; i + 1 < count; i += 2) pairs.push(i);
  return pairs;
}

/**
 * Hvilket av de tre kortene innstillingene svarer til — `null` når de ikke
 * svarer til noe av dem.
 *
 * `null` er ikke en feil. Den gamle appen har fire formater og tre bitrater,
 * og en profil som ble satt der (eller importert fra en annen maskin) er en
 * gyldig kombinasjon vi ikke har et kort for. Da sier kortet hva den ER i
 * stedet for å hake av «God» og stille flytte brukeren dit ved neste lagring.
 */
export function qualityIdFor(settings: Settings): QualityId | null {
  const format = String(settings.format ?? "mp3").toLowerCase();
  if (format === "flac") return "flac";
  if (format === "wav") return "wav";
  if (format === "mp3" && String(settings.bitrate ?? "256") === "256") {
    return "mp3";
  }
  return null;
}
