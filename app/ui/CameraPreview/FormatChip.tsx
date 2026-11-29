/**
 * «1920×1080 · 16:9 · 30 fps» — formatet kameraet gir og opptaket skriver.
 *
 * Bare når `CameraFormat` er kjent (se `camera-format-core.ts` for hvorfor
 * preview-JPEG-ens størrelse ikke duger). Avviket mellom valgt og levert er
 * den ene tingen chipen er høyrøstet om: dempet varselfarge og en tooltip.
 * `previewReduced` er bare i tooltipen — en frivillig trenger ikke vite at
 * forhåndsvisningen skåner opptaket, med mindre hun spør.
 */

import { t, tf } from "../../i18n";
import { formatChipView, type CameraFormat } from "./camera-format-core";
import styles from "./FormatChip.module.css";

export function FormatChip({
  format,
  testId = "camera-format-chip",
}: {
  format: CameraFormat | null;
  testId?: string;
}) {
  if (!format) return null;
  const v = formatChipView(format);
  const tips: string[] = [];
  if (v.mismatch) {
    tips.push(
      v.want
        ? tf("app.record.format.mismatch", { got: v.got, want: v.want })
        : tf("app.record.format.mismatchNoWant", { got: v.got }),
    );
  }
  if (v.fps) tips.push(tf("app.record.format.fpsDiffers", v.fps));
  if (v.reduced) tips.push(t("app.record.format.reduced"));
  return (
    <span
      data-testid={testId}
      data-mismatch={v.mismatch ? "true" : undefined}
      title={tips.length ? tips.join(" — ") : undefined}
      class={styles.chip}
    >
      {v.text}
    </span>
  );
}
