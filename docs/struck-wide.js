// The roadmap's pages hold wide tables: mark them, and struck.css gives
// the marked pages a wider text column.
if (location.pathname.includes("/roadmap/")) {
  document.documentElement.classList.add("struck-wide");
}
