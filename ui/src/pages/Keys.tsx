import { Navigate, useSearchParams } from "react-router-dom";
import GatewayKeys from "@/pages/gateway/Keys";

// Provider credentials moved to Providers; this page is gateway keys only.
export default function Keys() {
  const [params] = useSearchParams();
  if (params.get("tab") === "provider") return <Navigate to="/gateway/providers?status=all" replace />;
  return <GatewayKeys />;
}
