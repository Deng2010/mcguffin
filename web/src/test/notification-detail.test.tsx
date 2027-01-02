import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import NotificationDropdown from "../components/NotificationDropdown";
import NotificationDetailPage from "../features/notifications/NotificationDetailPage";
import { fetchNotification } from "../services/notification.service";
import { useNotifications } from "../NotificationContext";
import { ApiError } from "../services/api";
import type { Notification } from "../types";

vi.mock("../services/notification.service", () => ({
  fetchNotifications: vi.fn(),
  fetchNotification: vi.fn(),
  markNotificationRead: vi.fn(),
  markAllNotificationsRead: vi.fn(),
}));

vi.mock("../NotificationContext", () => ({
  useNotifications: vi.fn(),
}));

const unreadNotification: Notification = {
  id: "n-1",
  user_id: "u-1",
  title: "帖子有新回复",
  body: "你的帖子「通知测试」收到了新回复\n第二行内容",
  read: false,
  created_at: "2026-01-01T00:00:00Z",
  link: "/post/p-1",
};

function renderDropdown(
  notification: Notification,
  onMarkRead = vi.fn(),
  onClose = vi.fn(),
) {
  render(
    <MemoryRouter initialEntries={["/"]}>
      <Routes>
        <Route
          path="/"
          element={
            <NotificationDropdown
              notifications={[notification]}
              unreadCount={notification.read ? 0 : 1}
              open
              onClose={onClose}
              onMarkRead={onMarkRead}
              onMarkAllRead={vi.fn()}
            />
          }
        />
        <Route path="/notifications/:id" element={<div>通知详情页占位</div>} />
      </Routes>
    </MemoryRouter>,
  );
  return { onMarkRead, onClose };
}

describe("NotificationDropdown 点击通知", () => {
  it("点击未读通知会标记已读并跳转到通知详情页", () => {
    const { onMarkRead, onClose } = renderDropdown(unreadNotification);

    fireEvent.click(screen.getByText("帖子有新回复"));

    expect(screen.getByText("通知详情页占位")).toBeInTheDocument();
    expect(onMarkRead).toHaveBeenCalledWith("n-1");
    expect(onClose).toHaveBeenCalled();
  });

  it("点击已读通知只跳转详情页，不重复标记已读", () => {
    const { onMarkRead } = renderDropdown({
      ...unreadNotification,
      read: true,
    });

    fireEvent.click(screen.getByText("帖子有新回复"));

    expect(screen.getByText("通知详情页占位")).toBeInTheDocument();
    expect(onMarkRead).not.toHaveBeenCalled();
  });
});

function renderDetail() {
  return render(
    <MemoryRouter initialEntries={["/notifications/n-1"]}>
      <Routes>
        <Route
          path="/notifications/:id"
          element={<NotificationDetailPage />}
        />
        <Route path="/post/:id" element={<div>帖子详情占位</div>} />
      </Routes>
    </MemoryRouter>,
  );
}

describe("NotificationDetailPage 通知详情", () => {
  const markRead = vi.fn();
  const refresh = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    markRead.mockResolvedValue(undefined);
    refresh.mockResolvedValue(undefined);
    vi.mocked(useNotifications).mockReturnValue({
      notifications: [],
      unreadCount: 0,
      refresh,
      markRead,
      markAllRead: vi.fn(),
    });
  });

  it("展示标题、完整正文并标记未读通知为已读", async () => {
    vi.mocked(fetchNotification).mockResolvedValue(unreadNotification);

    renderDetail();

    expect(await screen.findByText("帖子有新回复")).toBeInTheDocument();
    expect(screen.getByText(/第二行内容/)).toBeInTheDocument();
    expect(fetchNotification).toHaveBeenCalledWith("n-1");
    await waitFor(() => expect(markRead).toHaveBeenCalledWith("n-1"));
    expect(refresh).toHaveBeenCalled();

    const link = screen.getByRole("link", { name: /查看相关页面/ });
    expect(link).toHaveAttribute("href", "/post/p-1");
  });

  it("已读通知不会再次标记已读", async () => {
    vi.mocked(fetchNotification).mockResolvedValue({
      ...unreadNotification,
      read: true,
    });

    renderDetail();

    expect(await screen.findByText("帖子有新回复")).toBeInTheDocument();
    expect(markRead).not.toHaveBeenCalled();
  });

  it("通知不存在时展示不存在提示", async () => {
    vi.mocked(fetchNotification).mockRejectedValue(
      new ApiError(404, "", "通知不存在或无权操作", "NOTIFICATION_NOT_FOUND"),
    );

    renderDetail();

    expect(await screen.findByText("通知不存在")).toBeInTheDocument();
    expect(screen.getByText("通知不存在或无权操作")).toBeInTheDocument();
  });
});
