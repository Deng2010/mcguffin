import { useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { useNotifications } from "../../NotificationContext";
import { fetchNotification } from "../../services/notification.service";
import { ApiError } from "../../services/api";
import { errorMessage } from "../../errors/normalize";
import { formatTime } from "../../utils/time";
import type { Notification } from "../../types";

function formatDateTime(value: string): string {
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  return d.toLocaleString("zh-CN", { hour12: false });
}

/** 通知详情：标题、完整正文、时间，以及关联内容入口。 */
export default function NotificationDetailPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const { markRead, refresh } = useNotifications();
  const [notification, setNotification] = useState<Notification | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notFound, setNotFound] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    setNotFound(false);
    setNotification(null);

    if (!id) {
      setError("通知不存在或无权查看");
      setNotFound(true);
      setLoading(false);
      return;
    }

    (async () => {
      try {
        const n = await fetchNotification(id);
        if (cancelled) return;
        setNotification(n);
        if (!n.read) {
          try {
            await markRead(n.id);
            if (cancelled) return;
            setNotification((prev) =>
              prev ? { ...prev, read: true } : prev,
            );
            // 重新拉取列表，让铃铛未读数与后端保持一致。
            await refresh();
          } catch {
            // 标记已读失败不影响查看通知内容。
          }
        }
      } catch (err) {
        if (cancelled) return;
        setNotFound(err instanceof ApiError && err.status === 404);
        setError(errorMessage(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [id, markRead, refresh]);

  if (loading) {
    return (
      <div className="max-w-3xl mx-auto px-6 py-8">
        <p className="py-12 text-center text-sm text-gray-400 dark:text-gray-500">
          加载中...
        </p>
      </div>
    );
  }

  if (!notification) {
    return (
      <div className="max-w-3xl mx-auto px-6 py-8">
        <div className="bg-white dark:bg-gray-900 border border-gray-300 dark:border-gray-700 shadow p-8 text-center">
          <h1 className="text-lg font-bold text-gray-800 dark:text-gray-100">
            {notFound ? "通知不存在" : "通知加载失败"}
          </h1>
          <p className="mt-2 text-sm text-gray-500 dark:text-gray-400 break-words">
            {error || "该通知可能已被删除，或您无权查看"}
          </p>
          <div className="mt-6 flex items-center justify-center gap-3">
            <button
              onClick={() => navigate(-1)}
              className="px-3 py-1.5 text-sm text-gray-600 dark:text-gray-400 border border-gray-300 dark:border-gray-700 hover:bg-gray-100 dark:hover:bg-gray-800"
            >
              返回上一页
            </button>
            <Link
              to="/"
              className="px-3 py-1.5 text-sm text-gray-600 dark:text-gray-400 border border-gray-300 dark:border-gray-700 hover:bg-gray-100 dark:hover:bg-gray-800"
            >
              返回首页
            </Link>
          </div>
        </div>
      </div>
    );
  }

  const link = notification.link?.trim() || "";
  const isExternalLink = /^https?:\/\//i.test(link);
  const isInternalLink = link.startsWith("/");

  return (
    <div className="max-w-3xl mx-auto px-6 py-8">
      <button
        onClick={() => navigate(-1)}
        className="mb-6 inline-flex items-center gap-1 px-3 py-1.5 text-sm text-gray-600 dark:text-gray-400 border border-gray-300 dark:border-gray-700 hover:bg-gray-100 dark:hover:bg-gray-800"
      >
        <svg
          className="w-3.5 h-3.5"
          fill="none"
          stroke="currentColor"
          viewBox="0 0 24 24"
        >
          <path
            strokeLinecap="round"
            strokeLinejoin="round"
            strokeWidth={2}
            d="M15 19l-7-7 7-7"
          />
        </svg>
        返回
      </button>

      <article className="bg-white dark:bg-gray-900 border border-gray-300 dark:border-gray-700 shadow p-6">
        <p className="text-xs text-gray-400 dark:text-gray-500 mb-2">通知</p>
        <h1 className="text-xl font-bold text-gray-800 dark:text-gray-100 break-words">
          {notification.title}
        </h1>
        <p className="mt-2 text-xs text-gray-400 dark:text-gray-500">
          <time
            dateTime={notification.created_at}
            title={formatDateTime(notification.created_at)}
          >
            {formatTime(notification.created_at)}
          </time>
          <span className="mx-1.5">·</span>
          {formatDateTime(notification.created_at)}
        </p>
        <div className="mt-5 pt-5 border-t border-gray-200 dark:border-gray-700 text-sm leading-relaxed text-gray-700 dark:text-gray-300 whitespace-pre-wrap break-words">
          {notification.body}
        </div>
        {(isExternalLink || isInternalLink) && (
          <div className="mt-6 pt-4 border-t border-gray-200 dark:border-gray-700">
            {isExternalLink ? (
              <a
                href={link}
                target="_blank"
                rel="noopener noreferrer"
                className="inline-flex items-center gap-1 px-3 py-1.5 text-sm text-white bg-gray-800 dark:bg-gray-700 hover:bg-gray-700 dark:hover:bg-gray-600"
              >
                查看相关页面 →
              </a>
            ) : (
              <Link
                to={link}
                className="inline-flex items-center gap-1 px-3 py-1.5 text-sm text-white bg-gray-800 dark:bg-gray-700 hover:bg-gray-700 dark:hover:bg-gray-600"
              >
                查看相关页面 →
              </Link>
            )}
          </div>
        )}
      </article>
    </div>
  );
}
