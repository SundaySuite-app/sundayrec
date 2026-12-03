/**
 * Kamerasporet — bildet til venstre på TA OPP når kameraet er på.
 *
 * Uten kamera finnes ikke sporet i det hele tatt: TA OPP er da en rolig,
 * anonym lydflate med opptaksknappen midt på («stille lydmodus»). Slås
 * kameraet på, åpner scenen plass til venstre og bildet vokser fram fra
 * kameraknappen i hjørnet; slås det av, krymper bildet inn igjen før plassen
 * lukkes (`RecordPage` eier overgangen, `usePresence` holder sporet montert
 * mens det animerer ut). Over bildet står bildeformatet til høyre; kamera-
 * bryteren og -valget bor i hjørnet av scenen, så de aldri flytter seg.
 *
 * Scenen blir stående montert mens et opptak starter — «bildet blinker ikke»
 * er pinnet i `e2e/record.spec.ts`.
 */

import { t } from "../../i18n";
import { settings } from "../../state/settings";
import { CameraPreview } from "../../ui/CameraPreview/CameraPreview";
import { useCameraFormat } from "../../ui/CameraPreview/camera-format";
import { FormatChip } from "../../ui/CameraPreview/FormatChip";
import styles from "./CameraStage.module.css";

export interface CameraStageProps {
  /** Kameratillegget er på (`videoEnabled`). Av = sporet er på vei ut. */
  enabled: boolean;
  /** Synlig slutt-tilstand; `false` = animer mot skjult (`usePresence`). */
  shown: boolean;
  /** Animer overgangen (bare etter et trykk på kameraknappen). */
  animate?: boolean;
  /**
   * Bildet bak scenen. Av mens opptaksoverlegget står oppå: overlegget viser
   * SAMME kameraøkt, og to bilder som males og dekodes hver gang et bilde
   * kommer er CPU brukt på noe ingen ser (svak Windows-PC midt i et opptak).
   * Økta deles (`camera-feed.ts`), så den som blir igjen mister ikke bildet.
   */
  picture?: boolean;
}

export function CameraStage({
  enabled,
  shown,
  animate = false,
  picture = true,
}: CameraStageProps) {
  const name = (settings.value.videoDeviceName ?? "").trim();
  const format = useCameraFormat();
  return (
    <div
      class={styles.slot}
      data-shown={shown ? "true" : "false"}
      data-anim={animate ? "true" : undefined}
      aria-hidden={enabled ? undefined : "true"}
    >
      <div class={styles.bar}>
        {enabled ? (
          <span class={styles.formatChip}>
            <FormatChip format={format} />
          </span>
        ) : null}
      </div>
      <div
        data-testid={enabled ? "camera-stage" : undefined}
        class={styles.picture}
      >
        {enabled && picture ? (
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
    </div>
  );
}
