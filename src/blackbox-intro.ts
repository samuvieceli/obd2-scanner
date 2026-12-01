// First-start question: turn the black box on or not. It starts off (it costs
// a little reading speed), so the person chooses once, knowing both sides.
// The answer is kept in the window storage, like the preferences; the choice
// itself lives in the preferences (Settings → Black box changes it later).

const KEY = "blackboxAsked";

/** Someone who already had the black box on (earlier versions started with
 * it on) keeps their choice: nothing to ask, and "keep off" must not switch
 * it off behind their back. Only an explicit `true` counts: `false` is also
 * what a new person's preferences hold before they answer. */
function alreadyOn(): boolean {
  try {
    const prefs: unknown = JSON.parse(localStorage.getItem("prefs") ?? "{}");
    return !!prefs && typeof prefs === "object" && (prefs as { blackbox?: unknown }).blackbox === true;
  } catch {
    return false;
  }
}

/** True until the person has answered. */
export function blackboxQuestionPending(): boolean {
  try {
    return localStorage.getItem(KEY) !== "1" && !alreadyOn();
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
