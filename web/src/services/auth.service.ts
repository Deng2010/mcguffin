import { apiFetch } from "./api";

export interface LoginPayload {
  identifier: string;
  password: string;
}

export interface InitStatus {
  initialized: boolean;
}

export interface InitAdminPayload {
  display_name: string;
  password: string;
  avatar_url?: string;
  [key: string]: any;
}

export async function fetchPermissions(): Promise<Record<string, string[]>> {
  return apiFetch<Record<string, string[]>>("/auth/permissions");
}

/** 当前用户的有效权限（角色权限 ∪ 个人授权 ∪ 成员组授权，已登录时可用）。 */
export async function fetchEffectivePermissions(): Promise<string[]> {
  return apiFetch<string[]>("/auth/effective-permissions");
}

export async function login(
  identifier: string,
  password: string,
): Promise<Record<string, any>> {
  return apiFetch<Record<string, any>>("/auth/login", {
    method: "POST",
    body: JSON.stringify({ identifier, password }),
  });
}

export async function logout(): Promise<Record<string, any>> {
  return apiFetch<Record<string, any>>("/logout", { method: "POST" });
}

export async function getInitStatus(): Promise<InitStatus> {
  return apiFetch<InitStatus>("/admin/init-status");
}

export async function initAdmin(
  body: InitAdminPayload,
): Promise<Record<string, any>> {
  return apiFetch<Record<string, any>>("/admin/init", {
    method: "POST",
    body: JSON.stringify(body),
  });
}
