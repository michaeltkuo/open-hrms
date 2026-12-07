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
import { SchedulePage } from "./pages/SchedulePage";
import { EventDetailPage } from "./pages/EventDetailPage";
import { ShiftBoardAdminPage } from "./pages/ShiftBoardAdminPage";
import { TimeEntriesPage } from "./pages/TimeEntriesPage";
import { TimesheetsPage } from "./pages/TimesheetsPage";
import { TimesheetDetailPage } from "./pages/TimesheetDetailPage";
import { WorkLogsPage } from "./pages/WorkLogsPage";
import { PaySchedulesPage } from "./pages/PaySchedulesPage";
import { WebhooksPage } from "./pages/WebhooksPage";
import { MyShiftsPage } from "./pages/MyShiftsPage";
import { MyClockPage } from "./pages/MyClockPage";
import { MyTimesheetPage } from "./pages/MyTimesheetPage";
import { MyWorkLogsPage } from "./pages/MyWorkLogsPage";
import { TimeOffPage } from "./pages/TimeOffPage";
import { TimeOffSettingsPage } from "./pages/TimeOffSettingsPage";
import { PayRunsPage } from "./pages/PayRunsPage";
import { PayRunDetailPage } from "./pages/PayRunDetailPage";
import { PayInputsPage } from "./pages/PayInputsPage";
import { ContractorPaymentsPage } from "./pages/ContractorPaymentsPage";
import { YearEndPage } from "./pages/YearEndPage";
import { ExportProfilesPage } from "./pages/ExportProfilesPage";
import { MyTimeOffPage } from "./pages/MyTimeOffPage";
import { MyPayPage } from "./pages/MyPayPage";
import { CasesPage } from "./pages/CasesPage";
import { CaseDetailPage } from "./pages/CaseDetailPage";
import { TrainingPage } from "./pages/TrainingPage";
import { OffboardingListPage } from "./pages/OffboardingListPage";
import { ReportsPage } from "./pages/ReportsPage";
import { CompliancePage } from "./pages/CompliancePage";
import { TermsPage } from "./pages/TermsPage";
import { MyGrowthPage } from "./pages/MyGrowthPage";
import { MyTrainingPage } from "./pages/MyTrainingPage";
import { MyCasesPage } from "./pages/MyCasesPage";
import { MyOffboardingPage } from "./pages/MyOffboardingPage";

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
        <Route path="/schedule" element={<SchedulePage />} />
        <Route path="/events/:id" element={<EventDetailPage />} />
        <Route path="/shift-board" element={<ShiftBoardAdminPage />} />
        <Route path="/time" element={<TimeEntriesPage />} />
        <Route path="/timesheets" element={<TimesheetsPage />} />
        <Route path="/timesheets/:workerId/:periodId" element={<TimesheetDetailPage />} />
        <Route path="/work-logs" element={<WorkLogsPage />} />
        <Route path="/pay-schedules" element={<PaySchedulesPage />} />
        <Route path="/webhooks" element={<WebhooksPage />} />
        <Route path="/me/shifts" element={<MyShiftsPage />} />
        <Route path="/me/clock" element={<MyClockPage />} />
        <Route path="/me/timesheet" element={<MyTimesheetPage />} />
        <Route path="/me/work-logs" element={<MyWorkLogsPage />} />
        <Route path="/time-off" element={<TimeOffPage />} />
        <Route path="/time-off/settings" element={<TimeOffSettingsPage />} />
        <Route path="/pay-runs" element={<PayRunsPage />} />
        <Route path="/pay-runs/:id" element={<PayRunDetailPage />} />
        <Route path="/pay-inputs" element={<PayInputsPage />} />
        <Route path="/contractor-payments" element={<ContractorPaymentsPage />} />
        <Route path="/year-end" element={<YearEndPage />} />
        <Route path="/export-profiles" element={<ExportProfilesPage />} />
        <Route path="/me/time-off" element={<MyTimeOffPage />} />
        <Route path="/me/pay" element={<MyPayPage />} />
        <Route path="/me/tax-forms" element={<MyPayPage />} />
        <Route path="/cases" element={<CasesPage />} />
        <Route path="/cases/:id" element={<CaseDetailPage />} />
        <Route path="/training" element={<TrainingPage />} />
        <Route path="/offboarding" element={<OffboardingListPage />} />
        <Route path="/reports" element={<ReportsPage />} />
        <Route path="/compliance" element={<CompliancePage />} />
        <Route path="/settings/terms" element={<TermsPage />} />
        <Route path="/me/growth" element={<MyGrowthPage />} />
        <Route path="/me/training" element={<MyTrainingPage />} />
        <Route path="/me/cases" element={<MyCasesPage />} />
        <Route path="/me/offboarding" element={<MyOffboardingPage />} />
      </Route>
    </Routes>
  );
}
