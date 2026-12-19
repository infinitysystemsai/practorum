import { createCn } from "cn/config"

// the type scale's sizes and the two widths (index.css): text-body is a size, not a color, so text-foreground must not drop it
export const cn = createCn({ extend: { classGroups: { "font-size": [{ text: ["body", "title", "page", "meta", "micro"] }], "max-w": [{ "max-w": ["list", "read"] }] } } })
