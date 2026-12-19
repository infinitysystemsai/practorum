---
name: document-files
description: Make a PDF, Word or Excel file for the user by writing a small JSON spec (report.pdf.json, memo.docx.json, data.xlsx.json) that Practorum turns into the real file.
---

# Make a document file

practorum's Files panel turns a document spec into the real file beside it: `report.pdf.json` makes `report.pdf`,
`memo.docx.json` makes `memo.docx`, `data.xlsx.json` makes `data.xlsx`. The user clicks "Make report.pdf" and the file
opens. Write the spec, then tell the user to open it in the Files panel.

The spec is one JSON object, at most 2 MB, text only (no pictures, links or files):

```json
{
  "title": "Quarter report",
  "markdown": "# Summary\n\nSales went up.\n\n- north\n- south\n\n| Region | Total |\n|---|---|\n| North | 12 |",
  "blocks": [
    { "heading": "Notes" },
    { "text": "A paragraph." },
    { "list": ["one", "two"] },
    { "table": [["Region", "Total"], ["North", 12]] }
  ]
}
```

- `markdown` takes headings (`#`), paragraphs, lists (`-`, `*`, `1.`) and tables (`| a | b |`); `blocks` come after it.
- A workbook takes `"sheets": [{ "name": "Data", "rows": [["name", "qty"], ["pens", 3]] }]`; each table in `blocks`
  becomes a sheet too. Numbers stay numbers.
- A PDF uses Latin letters only (other characters show as "?"): write a Word file for other scripts.
