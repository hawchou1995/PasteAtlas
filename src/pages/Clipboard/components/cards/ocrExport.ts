/** Convert detected rows into safe plain text for spreadsheet or Markdown paste. */
const rows = (text: string) => {
  return text.split("\n").map((line) => {
    return line.split("\t");
  });
};

export const ocrTsv = (text: string) => {
  return rows(text)
    .map((row) => {
      return row
        .map((cell) => {
          // A scanned document must not execute formulas when pasted into a spreadsheet.
          return /^[\s]*[=+\-@]/.test(cell) ? `'${cell}` : cell;
        })
        .join("\t");
    })
    .join("\n");
};

export const ocrMarkdown = (text: string) => {
  const cells = rows(text);
  const columns = cells[0]?.length ?? 0;
  if (
    cells.length < 2 ||
    columns < 2 ||
    !cells.every((row) => row.length === columns)
  ) {
    return text;
  }
  const escaped = cells.map((row) => {
    return row.map((cell) => cell.replace(/\\/g, "\\\\").replace(/\|/g, "\\|"));
  });
  const table = (row: string[]) => {
    return `| ${row.join(" | ")} |`;
  };
  return [
    table(escaped[0]),
    table(Array.from({ length: columns }, () => "---")),
    ...escaped.slice(1).map(table),
  ].join("\n");
};
