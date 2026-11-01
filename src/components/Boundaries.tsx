import { useState } from "react";
import ErrorBoundary, { errorText } from "./ErrorBoundary";
import Icon from "./Icon";
import { Button } from "@/components/ui/button";
import { t } from "../lib/i18n";

/**
 * 三处兜底界面。
 *
 * 刻意做得"难看一点"：出错时不假装正常，用户必须一眼看出这是降级状态，
 * 而不是以为功能就是这样。
 */

/** 路由级：这一页崩了，但导航栏还在，用户能切走 */
export function PageFallback({ onRetry }: { onRetry: () => void }) {
  return (
    <div className="boundary-page">
      <div className="boundary-card">
        <span className="boundary-icon">
          <Icon name="alert" size={20} />
        </span>
        <div>
          <div className="boundary-title">{t("这一页出错了")}</div>
          <div className="boundary-sub">
            {t("其它页面还能用。如果反复出错，先切到「流程」把内容复制出来。")}
          </div>
        </div>
        <Button size="sm" variant="outline" onClick={onRetry}>
          {t("重试")}
        </Button>
      </div>
    </div>
  );
}

/** 节点级：单张卡片崩了，其它节点照常 */
export function NodeFallback() {
  return (
    <div className="rf-node rf-node-broken">
      <div className="rf-node-bar" style={{ background: "var(--danger)" }} />
      <div className="rf-node-body">
        <div className="rf-node-head">
          <span className="rf-node-label">{t("节点渲染失败")}</span>
        </div>
        <div className="rf-node-sub">
          <span className="rf-summary">{t("属性数据可能不完整，删掉重加试试")}</span>
        </div>
      </div>
    </div>
  );
}

/**
 * 画布级：React Flow 整体崩了。
 *
 * 降级成**流程 JSON 只读视图 + 复制按钮**——用户此刻最怕的是
 * "我编辑了半小时的东西没了"，所以第一优先级是把数据交到他手里。
 */
export function CanvasFallback({ dump }: { dump: () => string }) {
  const [copied, setCopied] = useState(false);
  let text = "";
  let dumpError = "";
  try {
    text = dump();
  } catch (e) {
    dumpError = errorText(e);
  }

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className="boundary-canvas">
      <div className="boundary-canvas-head">
        <Icon name="alert" size={15} />
        <div>
          <strong>{t("画布渲染出错了")}</strong>
          <div className="faint small">
            {t("下面是这条流程的 JSON。复制出来保存好，再重新打开流程。")}
          </div>
        </div>
        <div className="spacer" />
        <Button size="sm" variant="outline" onClick={copy} disabled={!text}>
          {copied ? t("已复制") : t("复制 JSON")}
        </Button>
      </div>
      {dumpError ? (
        <div className="empty">{t("连 JSON 都生成失败了：")}{dumpError}</div>
      ) : (
        <pre className="boundary-json">{text}</pre>
      )}
    </div>
  );
}

/** 节点级包装：必须在 MacRpaNode 外层，否则捕不到它自己的渲染异常 */
export function withNodeBoundary<P extends object>(Inner: React.ComponentType<P>) {
  return function NodeBoundary(props: P) {
    return (
      <ErrorBoundary fallback={() => <NodeFallback />}>
        <Inner {...props} />
      </ErrorBoundary>
    );
  };
}
