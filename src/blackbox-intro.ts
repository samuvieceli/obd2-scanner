// First-start question: turn the black box on or not. It starts off (it costs
// a little reading speed), so the person chooses once, knowing both sides.
// The answer is kept in the window storage, like the preferences; the choice
// itself lives in the preferences (Settings → Black box changes it later).

const KEY = "blackboxAsked";

/** True until the person has answered. */
export function blackboxQuestionPending(): boolean {
  try {
    return localStorage.getItem(KEY) !== "1";
  } catch {
    // No storage: asking every time is better than never.
    return true;
  }
}

export function markBlackboxAnswered() {
  try {
    localStorage.setItem(KEY, "1");
  } catch {
    /* asked again next time */
  }
}
