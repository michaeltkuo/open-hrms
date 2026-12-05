import { Navigate, Route, Routes } from "react-router-dom";
import { Layout } from "./components/Layout";
import { getToken } from "./lib/api";
import { LoginPage } from "./pages/LoginPage";
import { EmployersPage } from "./pages/EmployersPage";
import { LocationsPage } from "./pages/LocationsPage";
import { AuditPage } from "./pages/AuditPage";

/**
 * Routes. Each work package adds its page here and a link in `components/Layout.tsx` NAV.
 */
export function App() {
  if (!getToken()) return <LoginPage />;
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route index element={<Navigate to="/employers" replace />} />
        <Route path="/employers" element={<EmployersPage />} />
        <Route path="/locations" element={<LocationsPage />} />
        <Route path="/audit" element={<AuditPage />} />
        {/* WP-107 adds: /roles, /departments, /workers, /workers/:id, /custom-fields */}
      </Route>
    </Routes>
  );
}
