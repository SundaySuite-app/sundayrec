/**
 * Bound* — `useSetting` + `SettingRow` + kontrollen, i ett.
 *
 * ## Hvorfor de finnes
 *
 * En innstilling er alltid de samme fem tingene: hooken, raden, kontrollen,
 * kvitteringen og feillinjen. Skrevet for hånd hver gang er det fem steder å
 * glemme å koble kvitteringen — og en rad uten kvittering ser ut som en rad
 * der ingenting ble lagret. Så: én komponent per kontrolltype, og siden sier
 * bare hvilken nøkkel og hva raden heter.
 *
 * ```tsx
 * <BoundToggle setting="notifyStart" label={t("…")} description={t("…")} />
 * ```
 *
 * ## Hva de IKKE gjør
 *
 * De finner ikke på tekst. Etikett, forklaring og valgalternativer kommer inn
 * som ferdig oversatte strenger fra kallstedet, fordi katalognøkkelen hører
 * til siden — et bibliotek som slo opp `settings.${key}.label` ville vært
 * usynlig for `check-i18n-keys.mjs`, og en manglende nøkkel ville blitt en tom
 * etikett ingen oppdager.
 *
 * De bestemmer heller ikke NÅR noe lagres. Det gjør `planCommit` i
 * `@lib/ui/bind-setting-core`, gjennom `useSetting().events`: en bryter
 * committer på valget. (Tekst- og tallfelt-variantene gikk ut i E9 — ingen
 * flate hadde lenger et fritekstfelt som en innstilling; `useSetting` kan
 * fortsatt bære dem, og kommer et nytt felt tilbake, skal det få sin Bound*
 * her med samme form.)
 */

import {
  useSetting,
  type ScalarSettingKey,
  type UseSettingOpts,
} from "../../settings/use-setting";
import type { Settings } from "../../state/settings";
import { RadioCards, type RadioOption } from "../RadioCards/RadioCards";
import { Select, type SelectOption } from "../Select/Select";
import { SettingRow } from "../SettingRow/SettingRow";
import { Toggle } from "../Toggle/Toggle";

/** Det hver Bound*-komponent deler. */
interface BoundBase<K extends ScalarSettingKey> {
  setting: K;
  label: string;
  description?: string;
  /** Forklaringen som verktøytips — se `SettingRow`. */
  quiet?: boolean;
  /** Slår av kontrollen uten å påstå hvorfor — bruk `Gate` for grunnen. */
  disabled?: boolean;
  /** Spør først. `recordingImminentGuard(...)` er den vanlige. */
  confirmIf?: UseSettingOpts<Settings[K]>["confirmIf"];
  testId?: string;
}

export function BoundToggle<K extends ScalarSettingKey>({
  setting,
  label,
  description,
  quiet,
  disabled = false,
  confirmIf,
  testId,
}: BoundBase<K>) {
  const bound = useSetting(setting, { kind: "toggle", confirmIf });
  return (
    <SettingRow
      label={label}
      description={description}
      quiet={quiet}
      receipt={bound.receipt}
      error={bound.error}
      disabled={disabled}
      testId={testId}
    >
      {(ids) => (
        <Toggle
          checked={bound.draft === true}
          onChange={(next) => bound.set(next)}
          disabled={disabled || bound.busy}
          labelId={ids.labelId}
          describedBy={ids.describedBy}
          testId={testId ? `${testId}-control-input` : undefined}
        />
      )}
    </SettingRow>
  );
}

export function BoundSelect<K extends ScalarSettingKey>({
  setting,
  label,
  description,
  options,
  disabled = false,
  confirmIf,
  testId,
}: BoundBase<K> & { options: readonly SelectOption[] }) {
  const bound = useSetting(setting, { kind: "select", confirmIf });
  return (
    <SettingRow
      label={label}
      description={description}
      receipt={bound.receipt}
      error={bound.error}
      disabled={disabled}
      testId={testId}
    >
      {(ids) => (
        <Select
          value={String(bound.draft ?? "")}
          options={options}
          onChange={(next) => bound.set(next)}
          disabled={disabled || bound.busy}
          labelId={ids.labelId}
          describedBy={ids.describedBy}
          testId={testId ? `${testId}-control-input` : undefined}
        />
      )}
    </SettingRow>
  );
}

export function BoundRadioCards<K extends ScalarSettingKey>({
  setting,
  label,
  description,
  options,
  columns,
  stacked = false,
  disabled = false,
  confirmIf,
  testId,
}: BoundBase<K> & {
  options: readonly RadioOption[];
  columns?: 1 | 2;
  /** Kortene i full bredde under teksten — se `SettingRow`. */
  stacked?: boolean;
}) {
  const bound = useSetting(setting, { kind: "radio", confirmIf });
  return (
    <SettingRow
      label={label}
      description={description}
      receipt={bound.receipt}
      error={bound.error}
      disabled={disabled}
      stacked={stacked}
      testId={testId}
    >
      {(ids) => (
        <RadioCards
          value={String(bound.draft ?? "")}
          options={options}
          columns={columns}
          onChange={(next) => bound.set(next)}
          disabled={disabled || bound.busy}
          labelId={ids.labelId}
          describedBy={ids.describedBy}
          testId={testId ? `${testId}-control-input` : undefined}
        />
      )}
    </SettingRow>
  );
}
