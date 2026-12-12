// Browse, Export and reviewed writes share one sequence for this window.
let lastRequestId = 0;

export function allocateRequestId(): number {
  if (lastRequestId === Number.MAX_SAFE_INTEGER) {
    throw new Error("Operation limit reached. Restart 900DB to continue.");
  }
  return ++lastRequestId;
}
