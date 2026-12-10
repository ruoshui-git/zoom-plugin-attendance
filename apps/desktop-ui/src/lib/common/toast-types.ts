export type ToastType = "success" | "error" | "info" | "warning";

export type ToastLink = { href: string; label: string };

export interface ToastMessage {
  id: string;
  type: ToastType;
  message: string;
  duration: number;
  remainingTime: number;
  paused: boolean;
  link?: ToastLink;
}
