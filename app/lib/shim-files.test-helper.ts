// The files `window.api` is made of, for the tests that read the shim as text.

import { readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));

/** `api-shim.ts` and every `shim-*.ts` beside it, the tests and the pure
 *  notifier slot left out. */
export function shimFiles(): string[] {
  const files = readdirSync(HERE).filter(
    (f) =>
      f === "api-shim.ts" ||
      (/^shim-.*\.ts$/.test(f) && !/\.test|-core\./.test(f)),
  );
  if (files.length < 10)
    throw new Error(
      `the shim has only ${files.length} files: a check that reads nothing`,
    );
  return files.map((f) => join(HERE, f));
}
