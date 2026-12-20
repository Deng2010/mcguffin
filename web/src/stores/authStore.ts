import { create } from "zustand";
import { apiFetch, getToken, setToken, clearToken } from "../services/api";
import {
  fetchEffectivePermissions,
  fetchPermissions,
  logout as authServiceLogout,
} from "../services/auth.service";
import type { User, Permission } from "../types";
import { defaultRolePermissions } from "../types";

// ============== State & Actions ==============

interface AuthState {
  user: User | null;
  isAuthenticated: boolean;
  loading: boolean;
  permMap: Record<string, string[]> | null;
  permMapLoading: boolean;
  /** 当前用户的有效权限集合（角色 ∪ 个人 ∪ 成员组）。未登录时为 null。 */
  effectivePermissions: string[] | null;
  login: () => void;
  accountLogin: (
    identifier: string,
    password: string,
  ) => Promise<{ success: boolean; message: string }>;
  logout: () => void;
  hasPermission: (permission: Permission) => boolean;
  refreshUser: () => Promise<void>;
  refreshPermissions: () => Promise<void>;
}

export const useAuthStore = create<AuthState>()((set, get) => ({
  user: null,
  isAuthenticated: false,
  loading: true,
  permMap: null,
  permMapLoading: true,
  effectivePermissions: null,

  login: () => {
    window.location.href = "/api/oauth/authorize";
  },

  accountLogin: async (identifier, password) => {
    try {
      const trimmed = identifier.trim();
      if (!trimmed) {
        return { success: false, message: "请输入账户名或显示名称" };
      }
      const res = await apiFetch<{
        success: boolean;
        message: string;
        token?: string;
      }>("/auth/login", {
        method: "POST",
        body: JSON.stringify({ identifier: trimmed, password }),
      });
      if (res.success && res.token) {
        setToken(res.token);
        await get().refreshUser();
        await get().refreshPermissions();
      }
      return { success: res.success, message: res.message };
    } catch (err) {
      return { success: false, message: `请求失败: ${err}` };
    }
  },

  logout: async () => {
    try {
      await authServiceLogout();
    } catch {
      /* ignore — token might be invalid */
    }
    clearToken();
    set({ user: null, isAuthenticated: false, effectivePermissions: null });
  },

  refreshUser: async () => {
    const token = getToken();
    if (!token) {
      set({ user: null, isAuthenticated: false, loading: false });
      return;
    }
    try {
      const me = await apiFetch<User>("/user/me");
      set({ user: me, isAuthenticated: true, loading: false });
    } catch {
      clearToken();
      set({ user: null, isAuthenticated: false, loading: false });
    }
  },

  refreshPermissions: async () => {
    // 角色→权限映射（公开接口，用于未登录/回退场景）
    try {
      const map = await fetchPermissions();
      set({ permMap: map, permMapLoading: false });
    } catch {
      set({ permMapLoading: false });
    }
    if (!getToken()) {
      set({ effectivePermissions: null });
      return;
    }
    try {
      const effective = await fetchEffectivePermissions();
      set({ effectivePermissions: effective });
    } catch {
      set({ effectivePermissions: null });
    }
  },

  hasPermission: (permission) => {
    const { user, permMap, permMapLoading, effectivePermissions } = get();
    if (!user) {
      return permission === "view_showcase";
    }
    const effectiveRole =
      user.effective_role ??
      (user.team_status === "pending"
        ? ("guest" as any)
        : user.team_status === "none" && user.role === "guest"
          ? "guest"
          : user.role === "member" && user.team_status === "joined"
            ? "member"
            : user.role);
    // 超级管理员始终拥有全部权限：与后端不变量一致，不依赖可配置的角色映射。
    if (user.role === "superadmin" || effectiveRole === "superadmin") {
      return true;
    }
    // 后端合并后的有效权限（含个人授权与成员组授权）优先。
    if (effectivePermissions) {
      if (effectivePermissions.includes("*")) return true;
      return effectivePermissions.includes(permission);
    }
    if (permMapLoading) {
      return permission === "view_showcase";
    }
    const map =
      permMap ??
      (defaultRolePermissions as unknown as Record<string, Permission[]>);
    const userPerms = map[effectiveRole];
    if (!userPerms) return false;
    if (userPerms.includes("*" as any)) return true;
    return userPerms.includes(permission);
  },
}));

// ============== Initialization ==============
// Call once from App.tsx to kick off async bootstrapping.

export async function initAuth() {
  // Fetch role→permissions mapping + the current user's effective permissions.
  await useAuthStore.getState().refreshPermissions();
  // Refresh user from stored token (if any)
  await useAuthStore.getState().refreshUser();
}
