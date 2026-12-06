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
import { NotificationsPage } from "./pages/NotificationsPage";
import { UsersPage } from "./pages/UsersPage";
import { PendingActionsPage } from "./pages/PendingActionsPage";
import { ImportPage } from "./pages/ImportPage";
import { DocumentsPage } from "./pages/DocumentsPage";
import { TemplatesPage } from "./pages/TemplatesPage";
import { OffersPage } from "./pages/OffersPage";
import { OfferEditPage } from "./pages/OfferEditPage";
import { OnboardingPage } from "./pages/OnboardingPage";
import { PoliciesPage } from "./pages/PoliciesPage";
import { MyHomePage } from "./pages/MyHomePage";
import { MyOnboardingPage } from "./pages/MyOnboardingPage";
import { MyPoliciesPage } from "./pages/MyPoliciesPage";
import { MyDocumentsPage } from "./pages/MyDocumentsPage";
import { OfferPublicPage } from "./pages/OfferPublicPage";
import { InvitePage } from "./pages/InvitePage";
import { ResetPage } from "./pages/ResetPage";
import { ForgotPage } from "./pages/ForgotPage";

/**
 * Routes. Each work package adds its page here and a link in `components/Layout.tsx` NAV.
 */
export function App() {
  return (
    <Routes>
      {/* Public pages: no sign-in (v0.2). */}
      <Route path="/o/:token" element={<OfferPublicPage />} />
      <Route path="/invite/:token" element={<InvitePage />} />
      <Route path="/reset/:token" element={<ResetPage />} />
      <Route path="/forgot" element={<ForgotPage />} />
      <Route path="*" element={<SignedIn />} />
    </Routes>
  );
}

function SignedIn() {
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
        <Route path="/notifications" element={<NotificationsPage />} />
        <Route path="/users" element={<UsersPage />} />
        <Route path="/pending-actions" element={<PendingActionsPage />} />
        <Route path="/import" element={<ImportPage />} />
        <Route path="/documents" element={<DocumentsPage />} />
        <Route path="/templates" element={<TemplatesPage />} />
        <Route path="/offers" element={<OffersPage />} />
        <Route path="/offers/:id" element={<OfferEditPage />} />
        <Route path="/onboarding" element={<OnboardingPage />} />
        <Route path="/policies" element={<PoliciesPage />} />
        <Route path="/me" element={<MyHomePage />} />
        <Route path="/me/onboarding" element={<MyOnboardingPage />} />
        <Route path="/me/policies" element={<MyPoliciesPage />} />
        <Route path="/me/documents" element={<MyDocumentsPage />} />
      </Route>
    </Routes>
  );
}
