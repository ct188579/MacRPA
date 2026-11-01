/**
 * 设置 → 通用 →「软件更新」。
 *
 * 完整的更新闭环：检查（手动 / 启动静默）→ 展示版本与发布说明 →
 * 下载（进度条）→ 用户亲手点「重启更新」才重启。最后一步刻意不自动：
 * 用户可能正在录制器里录东西、正跑着一条流程，进程说退就退会把人吓到。
 *
 * 浏览器预览里没有更新通道（插件 API 不存在），整卡降级成一行说明。
 */

import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { useI18n } from "../lib/i18n";
import { isTauri } from "../lib/mock";
import {
  checkForUpdate,
  installUpdate,
  relaunchToUpdate,
  subscribeUpdate,
  updateState,
  type UpdateState,
} from "../lib/updater";
import Icon from "./Icon";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Progress } from "@/components/ui/progress";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";

export function UpdateCard() {
  const { t } = useI18n();
  const [, bump] = useState(0);
  const [current, setCurrent] = useState<string>("");

  useEffect(() => {
    const un = subscribeUpdate(() => bump((n) => n + 1));
    if (isTauri()) {
      getVersion()
        .then(setCurrent)
        .catch(() => setCurrent(""));
    }
    // 启动静默检查可能已经把状态置为 available：挂载时同步一次
    const st = updateState();
    if (st.status === "available") bump((n) => n + 1);
    return un;
  }, []);

  const s: UpdateState = updateState();
  const busy = s.status === "checking" || s.status === "downloading";

  return (
    <Card>
      <CardHeader className="gap-0 px-3.5 py-2.5">
        <CardTitle className="text-[13px] font-medium text-[var(--ink)]">{t("软件更新")}</CardTitle>
        <div className="spacer" />
        {current && (
          <span className="faint tiny">
            {t("当前版本 {v}", { v: current })}
          </span>
        )}
      </CardHeader>
      <CardContent className="px-3.5 pb-3">
        {!isTauri() ? (
          <div className="muted small">
            {t("浏览器预览里没有更新通道，应用内检查即可。")}
          </div>
        ) : (
          <>
            <div className="row" style={{ gap: 10, alignItems: "center" }}>
              {s.status !== "ready" && (
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void checkForUpdate(false)}
                  disabled={busy}
                >
                  <Icon name="refresh" size={12} />
                  {s.status === "checking" ? t("检查中…") : t("检查更新")}
                </Button>
              )}
              {s.status === "available" && (
                <Button size="sm" onClick={() => void installUpdate()}>
                  <Icon name="download" size={12} />
                  {t("下载并安装")}
                </Button>
              )}
              {s.status === "downloading" && (
                <span className="small">
                  {t("下载中… {p}%", { p: String(s.progress ?? 0) })}
                </span>
              )}
              {s.status === "ready" && (
                <>
                  <Badge
                    variant="outline"
                    className="border-[var(--ok)]/30 bg-[var(--ok-soft)] text-[var(--ok)]"
                  >
                    <span className="dot" />
                    {t("已就绪，重启后生效")}
                  </Badge>
                  <Button size="sm" onClick={() => void relaunchToUpdate()}>
                    <Icon name="power" size={12} />
                    {t("重启更新")}
                  </Button>
                </>
              )}
              {s.status === "upToDate" && (
                <span className="small" style={{ color: "var(--ok)" }}>
                  {t("已是最新版本")}
                </span>
              )}
            </div>

            {s.status === "downloading" && (
              <Progress value={s.progress ?? 0} className="mt-2.5 h-1 bg-[var(--panel-3)] [&>div]:bg-brand" />
            )}

            {s.status === "available" && (
              <div className="small" style={{ marginTop: 10, lineHeight: 1.7 }}>
                <strong>{t("发现新版本 {v}", { v: s.version ?? "" })}</strong>
                {s.notes?.trim() && (
                  <div
                    className="muted tiny"
                    style={{ marginTop: 6, whiteSpace: "pre-wrap", maxHeight: 160, overflow: "auto" }}
                  >
                    {s.notes}
                  </div>
                )}
                <div className="faint tiny" style={{ marginTop: 6 }}>
                  {t(
                    "安装会原地替换 /Applications/MacRPA.app，流程与设置保留；替换完成后需要重启应用。"
                  )}
                </div>
              </div>
            )}

            {s.status === "error" && (
              <div
                className="mono small"
                style={{ marginTop: 10, color: "var(--danger)", whiteSpace: "pre-wrap" }}
              >
                {s.error}
              </div>
            )}

            <div className="faint tiny" style={{ marginTop: 10, lineHeight: 1.7 }}>
              {t(
                "更新包经 minisign 签名校验（与苹果签名无关），替换后不会重新触发 Gatekeeper。"
              )}
            </div>
          </>
        )}
      </CardContent>
    </Card>
  );
}
