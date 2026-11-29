import { createContext, useContext } from "react";
import { de } from "./de.ts";
import { en } from "./en.ts";

/** Every message key with the shape of its value (text or a function of parameters). */
export type Catalogue = {
  [K in keyof typeof de]: (typeof de)[K] extends string ? string : (typeof de)[K];
};
export type Lang = "de" | "en";

export const catalogues: Record<Lang, Catalogue> = { de, en };

export const LangContext = createContext<Lang>("de");

/** The catalogue of the current language. */
export function useT(): Catalogue {
  return catalogues[useContext(LangContext)];
}

/** The BCP 47 locale for number and date formatting. */
export function locale(lang: Lang): string {
  return lang === "de" ? "de-DE" : "en-GB";
}
