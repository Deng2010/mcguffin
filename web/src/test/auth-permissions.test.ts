import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("../services/auth.service", () => ({
  fetchPermissions: vi.fn(),
  fetchEffectivePermissions: vi.fn(),
  logout: vi.fn(),
}));

import { useAuthStore } from "../stores/authStore";
import {
  fetchPermissions,
  fetchEffectivePermissions,
} from "../services/auth.service";

function setUser(user: Record<string, unknown>) {
  useAuthStore.setState({
    user: user as never,
    isAuthenticated: true,
    loading: false,
    permMapLoading: false,
  });
}

beforeEach(() => {
  localStorage.clear();
  vi.clearAllMocks();
  useAuthStore.setState({
    user: null,
    isAuthenticated: false,
    loading: false,
    permMap: null,
    permMapLoading: false,
    effectivePermissions: null,
  });
});

describe("authStore.hasPermission", () => {
  it("superadmin 始终拥有全部权限（即使角色映射缺少 superadmin）", () => {
    setUser({ id: "admin", role: "superadmin", effective_role: "superadmin" });
    useAuthStore.setState({ permMap: { admin: [] } });
    const { hasPermission } = useAuthStore.getState();
    expect(hasPermission("access_admin")).toBe(true);
    expect(hasPermission("view_pending_problems")).toBe(true);
    expect(hasPermission("manage_backups")).toBe(true);
  });

  it("优先使用后端合并后的有效权限（含个人/成员组授权）", () => {
    setUser({ id: "u-1", role: "member", effective_role: "member" });
    useAuthStore.setState({
      permMap: { member: ["view_showcase"] },
      effectivePermissions: ["view_showcase", "manage_tags"],
    });
    const { hasPermission } = useAuthStore.getState();
    expect(hasPermission("view_showcase")).toBe(true);
    expect(hasPermission("manage_tags")).toBe(true);
    expect(hasPermission("access_admin")).toBe(false);
  });

  it("refreshPermissions 同时刷新角色映射与有效权限", async () => {
    localStorage.setItem("mcguffin_token", "test-token");
    vi.mocked(fetchPermissions).mockResolvedValue({
      admin: ["access_admin"],
      superadmin: ["*"],
    });
    vi.mocked(fetchEffectivePermissions).mockResolvedValue([
      "access_admin",
      "manage_tags",
    ]);

    await useAuthStore.getState().refreshPermissions();

    expect(useAuthStore.getState().permMap).toEqual({
      admin: ["access_admin"],
      superadmin: ["*"],
    });
    expect(useAuthStore.getState().effectivePermissions).toEqual([
      "access_admin",
      "manage_tags",
    ]);
  });
});
