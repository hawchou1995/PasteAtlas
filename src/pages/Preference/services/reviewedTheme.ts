export interface ReviewedTheme {
  css: string;
  before: string;
}

/** Caller already confirmed an exact preview in a native dialog. */
export async function commitReviewedTheme(
  review: ReviewedTheme,
  css: string,
  current: () => string,
  validate: (css: string) => Promise<unknown>,
  consume: () => Promise<unknown>,
  save: (css: string) => Promise<unknown>,
): Promise<boolean> {
  if (review.css !== css || current() !== review.before) return false;
  await validate(css);
  if (current() !== review.before) return false;
  await consume();
  if (current() !== review.before) return false;
  await save(css);
  return true;
}
