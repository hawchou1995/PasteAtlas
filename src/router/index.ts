import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useMount } from "ahooks";
import { type ComponentType, createElement } from "react";
import { createHashRouter, Outlet } from "react-router";
import { notifyWindowReady } from "@/commands";

function ReadyRoute() {
  // Notify Rust only after the selected lazy route has loaded and mounted.
  useMount(() => {
    void notifyWindowReady(getCurrentWebviewWindow().label);
  });

  return createElement(Outlet);
}

/** Defer each window's page and its dependencies until the route is selected. */
function lazyPage(load: () => Promise<{ default: ComponentType }>) {
  return async () => {
    return { Component: (await load()).default };
  };
}

export const router = createHashRouter([
  {
    Component: ReadyRoute,
    children: [
      { lazy: lazyPage(() => import("@/pages/Clipboard")), path: "/" },
      {
        lazy: lazyPage(() => import("@/pages/Preference")),
        path: "/preference",
      },
      {
        lazy: lazyPage(() => import("@/pages/Onboarding")),
        path: "/onboarding",
      },
      {
        lazy: lazyPage(() => import("@/pages/ContextMenu")),
        path: "/context-menu",
      },
      {
        lazy: async () => {
          return {
            Component: (await import("@/pages/ContextMenu")).ContextSubmenu,
          };
        },
        path: "/context-submenu",
      },
      { lazy: lazyPage(() => import("@/pages/Preview")), path: "/preview" },
      { lazy: lazyPage(() => import("@/pages/Update")), path: "/update" },
    ],
    HydrateFallback: () => {
      return null;
    },
  },
]);
