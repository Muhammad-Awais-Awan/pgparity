import { useEffect, useMemo, useState } from "react";
import { NavLink, Route, Routes, useLocation } from "react-router-dom";
import Dashboard from "./pages/Dashboard";
import Docs from "./pages/Docs";
import Landing from "./pages/Landing";

export default function App() {
  const [theme, setTheme] = useState<"dark" | "light">(() => {
    return (localStorage.getItem("pgparity-theme") as "dark" | "light") || "dark";
  });
  const [menuOpen, setMenuOpen] = useState(false);
  const location = useLocation();

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    localStorage.setItem("pgparity-theme", theme);
  }, [theme]);

  useEffect(() => {
    setMenuOpen(false);
  }, [location.pathname]);

  const crumb = useMemo(() => {
    if (location.pathname.startsWith("/dashboard")) return "Team / Dashboard";
    if (location.pathname.startsWith("/docs")) return "Docs / Quickstart";
    return "Product / Overview";
  }, [location.pathname]);

  return (
    <div className={`shell ${menuOpen ? "menu-open" : ""}`}>
      <aside className="sidebar">
        <div className="brand">
          <mark>Pp</mark>
          pgparity
        </div>
        <nav className="nav">
          <NavLink to="/" end className={({ isActive }) => (isActive ? "active" : "")}>
            Overview
          </NavLink>
          <NavLink to="/dashboard" className={({ isActive }) => (isActive ? "active" : "")}>
            Dashboard
          </NavLink>
          <NavLink to="/docs" className={({ isActive }) => (isActive ? "active" : "")}>
            Quickstart
          </NavLink>
        </nav>
        <div className="muted" style={{ marginTop: "auto", fontSize: 12, padding: 8 }}>
          Apache-2.0 · single binary
        </div>
      </aside>
      <div className="main">
        <header className="topbar">
          <button
            className="btn menu-btn"
            aria-label="Open navigation"
            onClick={() => setMenuOpen((v) => !v)}
          >
            Menu
          </button>
          <div className="crumb">
            pgparity / <b>{crumb}</b>
          </div>
          <button
            className="theme-toggle"
            onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
          >
            {theme === "dark" ? "Light" : "Dark"} mode
          </button>
        </header>
        <Routes>
          <Route path="/" element={<Landing />} />
          <Route path="/docs" element={<Docs />} />
          <Route path="/dashboard" element={<Dashboard />} />
        </Routes>
      </div>
    </div>
  );
}
