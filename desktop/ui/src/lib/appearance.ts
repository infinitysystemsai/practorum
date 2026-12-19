// Appearance settings are applied by public/appearance.js, which index.html also runs before the first paint.
import type { Settings } from "@/lib/settings"

type Api = { apply: (s: Settings) => boolean; accents: Record<string, [string, string]>; readable: (hex: string, dark: boolean) => string }
const api = () => (window as unknown as { practorumAppearance?: Api }).practorumAppearance

/** Apply the settings to <html>; true when the dark scheme is on. */
export const applyAppearance = (s: Settings) => api()?.apply(s) ?? false
export const accentSwatches = () => Object.entries(api()?.accents ?? {})
export const readableAccent = (hex: string, dark: boolean) => api()?.readable(hex, dark) ?? hex

// Graphite is the one a new install starts with ("default" is the id of the emerald preset, kept for saved settings)
export const PRESETS: [string, string][] = [["graphite", "Graphite"], ["default", "Emerald"], ["navy", "Navy"], ["forest", "Forest"],
  ["ember", "Ember"], ["parchment", "Parchment"], ["arctic", "Arctic"], ["plum", "Plum"], ["blossom", "Blossom"], ["ocean", "Ocean"],
  ["contrast", "High contrast"]]
export const UI_FONTS: [string, string][] = [["geist", "Geist"], ["system", "System"], ["serif", "System serif"], ["rounded", "System rounded"]]
export const CODE_FONTS: [string, string][] = [["geist", "Geist Mono"], ["system", "System mono"], ["menlo", "Menlo"]]
