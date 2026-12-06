import { Navigate, Route, Routes } from "react-router-dom";
import { Layout } from "./components/Layout";
import { getToken } from "./lib/api";
import { LoginPage } from "./pages/LoginPage";
import { EmployersPage } from "./pages/EmployersPage";
import { LocationsPage } from "./pages/LocationsPage";
import { AuditPage } from "./pages/AuditPage";
import { JobRolesPage } from "./pages/JobRolesPage";
import { DepartmentsPage } from "./pages/DepartmentsPage";
import { WorkersPage } from "./pages/WorkersPage";
import { WorkerDetailPage } from "./pages/WorkerDetailPage";
import { CustomFieldsPage } from "./pages/CustomFieldsPage";
import { PersonnelActionsPage } from "./pages/PersonnelActionsPage";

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
        <Route path="/roles" element={<JobRolesPage />} />
        <Route path="/departments" element={<DepartmentsPage />} />
        <Route path="/workers" element={<WorkersPage />} />
        <Route path="/workers/:id" element={<WorkerDetailPage />} />
        <Route path="/personnel-actions" element={<PersonnelActionsPage />} />
        <Route path="/custom-fields" element={<CustomFieldsPage />} />
      </Route>
    </Routes>
  );
}
