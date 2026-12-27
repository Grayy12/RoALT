export const cardFlex = (width: number | undefined, detailed: boolean) => {
  const base = detailed ? 280 : 180;
  const minWidth = `min(${detailed ? 260 : 160}px, 100%)`;
  return width ? { flex: `0 1 ${width}px`, minWidth } : { flex: `1 1 ${base}px`, maxWidth: base * 1.25, minWidth };
};
