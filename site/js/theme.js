// Loaded in <head> before anything is drawn, so a saved theme does not flash the other one first.
// The page follows the system's light or dark setting unless the visitor picked a theme with the header button.
(function () {
  const root = document.documentElement;
  root.classList.add("js");
  try {
    const saved = localStorage.getItem("theme");
    if (saved === "light" || saved === "dark") root.dataset.theme = saved;
  } catch {
    // Storage is blocked: follow the system.
  }
})();
