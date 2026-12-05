import { describe, expect, it } from "vitest";
import { de } from "./de.ts";
import { en } from "./en.ts";

describe("catalogues (SC-005)", () => {
  it("have the same keys and the same shape", () => {
    expect(Object.keys(en).sort()).toEqual(Object.keys(de).sort());
    for (const k of Object.keys(de) as (keyof typeof de)[]) expect(typeof en[k]).toBe(typeof de[k]);
  });
});
