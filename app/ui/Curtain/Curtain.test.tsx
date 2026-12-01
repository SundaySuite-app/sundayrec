/**
 * Gardinet: registerreglene («bare ett om gangen») og markupen (lukket =
 * `inert` + `aria-hidden`, åpent = dialog med navn og lukk-knapp). Fokus, Esc og
 * fokus tilbake trenger en ekte DOM og bevises i `e2e/curtain.spec.ts`.
 */

import { render } from "preact-render-to-string";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { Curtain } from "./Curtain";
import { claimCurtain, openCurtainId, releaseCurtain } from "./curtain-core";

describe("curtain-core", () => {
  beforeEach(() => {
    releaseCurtain("a");
    releaseCurtain("b");
  });

  it("holder ett gardin om gangen: et nytt lukker det forrige", () => {
    const closeA = vi.fn();
    const closeB = vi.fn();
    claimCurtain("a", closeA);
    expect(openCurtainId()).toBe("a");
    claimCurtain("b", closeB);
    expect(closeA).toHaveBeenCalledTimes(1);
    expect(closeB).not.toHaveBeenCalled();
    expect(openCurtainId()).toBe("b");
  });

  it("å gi fra seg en plass som ikke er din gjør ingenting", () => {
    claimCurtain("a", () => {});
    claimCurtain("b", () => {});
    releaseCurtain("a");
    expect(openCurtainId()).toBe("b");
    releaseCurtain("b");
    expect(openCurtainId()).toBeNull();
  });

  it("samme gardin som melder seg to ganger lukker ikke seg selv", () => {
    const close = vi.fn();
    claimCurtain("a", close);
    claimCurtain("a", close);
    expect(close).not.toHaveBeenCalled();
  });
});

describe("Curtain markup", () => {
  it("lukket: inert og skjult, men i treet", () => {
    const html = render(
      <Curtain side="right" open={false} onClose={() => {}} title="Lyd" />,
    );
    expect(html).toContain('data-open="false"');
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain("inert");
    expect(html).not.toContain('data-testid="curtain-scrim"');
  });

  it("åpent: dialog med tittel, lukk-knapp og slør", () => {
    const html = render(
      <Curtain
        side="bottom"
        open
        onClose={() => {}}
        title="Ukeplan"
        height="60%"
        footer={<span>{"bunn"}</span>}
      >
        <p>{"innhold"}</p>
      </Curtain>,
    );
    expect(html).toContain('role="dialog"');
    expect(html).toContain('data-curtain="bottom"');
    expect(html).toContain('data-open="true"');
    expect(html).toContain("Ukeplan");
    expect(html).toContain("height:60%");
    expect(html).toContain('data-testid="curtain-scrim"');
    expect(html).toContain('data-testid="curtain-close"');
    expect(html).toContain("bunn");
  });
});
