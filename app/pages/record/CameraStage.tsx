/**
 * Kamerasporet — den faste plassen til venstre på TA OPP («Låst skjerm»).
 *
 * Plassen er der hele tiden: er kamera på, står bildet her (bakendens
 * side-kopi som aldri bremser opptaket); uten kamera står en rolig
 * plassholder, så ingenting flytter seg når kameraet slås av eller på.
 * Over plassen: kamerabryteren og -valget til venstre, bildeformatet til høyre.
 * Start-knappen og måleren bor i kolonnen ved siden av (`RecordPage`).
 *
 * Scenen blir stående montert mens et opptak starter — «bildet blinker ikke»
 * er pinnet i `e2e/record.spec.ts`.
 */

import { t } from "../../i18n";
import { settings } from "../../state/settings";
import { CameraPreview } from "../../ui/CameraPreview/CameraPreview";
import { useCameraFormat } from "../../ui/CameraPreview/camera-format";
import { FormatChip } from "../../ui/CameraPreview/FormatChip";
import { Icon } from "../../ui/Icon/Icon";
import { CameraControls, type CameraToggle } from "./CameraControls";
import styles from "./CameraStage.module.css";
import type { SourceState } from "./record-core";

export interface CameraStageProps {
  source: SourceState;
  camera: CameraToggle;
  /** Kameratillegget er på (`videoEnabled`). */
  enabled: boolean;
  /**
   * Bildet bak scenen. Av mens opptaksoverlegget står oppå: overlegget viser
   * SAMME kameraøkt, og to bilder som males og dekodes hver gang et bilde
   * kommer er CPU brukt på noe ingen ser (svak Windows-PC midt i et opptak).
   * Økta deles (`camera-feed.ts`), så den som blir igjen mister ikke bildet.
   */
  picture?: boolean;
}

export function CameraStage({
  camera,
  enabled,
  picture = true,
}: CameraStageProps) {
  const name = (settings.value.videoDeviceName ?? "").trim();
  const format = useCameraFormat();
  return (
    <div class={styles.slot}>
      <div class={styles.bar}>
        <CameraControls place="bar" enabled={camera} />
        {enabled ? (
          <span class={styles.formatChip}>
            <FormatChip format={format} />
          </span>
        ) : null}
      </div>
      {enabled ? (
        <div data-testid="camera-stage" class={styles.picture}>
          {picture ? (
            <CameraPreview
              fill
              slots={{
                tl: (
                  <span class={styles.name}>
                    <span aria-hidden="true" class={styles.live} />
                    {name || t("app.record.camDefault")}
                  </span>
                ),
              }}
            />
          ) : null}
        </div>
      ) : (
        <div data-testid="camera-placeholder" class={styles.placeholder}>
          <Icon name="camera" size={40} strokeWidth={1.4} />
          <span>{t("app.record.noPicture")}</span>
        </div>
      )}
    </div>
  );
}
