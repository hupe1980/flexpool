// Whom a delivery is for, in the operator's words (028 US4).
import { describe, expect, it } from "vitest";
import type { Delivery } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { en } from "../i18n/en.ts";
import { audience } from "./Deliveries.tsx";

const delivery = (patch: Partial<Delivery>): Delivery =>
  ({ id: 1, audience: null, operator: null, ...patch }) as Delivery;

describe("audience", () => {
  it("names a grid operator's market by its domain", () => {
    const d = delivery({ audience: "market", operator: "netz-nord.example" });
    expect(audience(de, d)).toBe("Markt von netz-nord.example");
    expect(audience(en, d)).toBe("market of netz-nord.example");
  });
  it("names erasure and paging receivers", () => {
    expect(audience(de, delivery({ audience: "erasure" }))).toBe("Löschbestätigungen");
    expect(audience(en, delivery({ audience: "alarms" }))).toBe("alarm pages");
  });
  it("says nothing for a receiver that is no longer configured", () => {
    expect(audience(de, delivery({}))).toBeNull();
  });
});
