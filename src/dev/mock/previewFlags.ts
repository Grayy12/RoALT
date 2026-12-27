export const preview = new URLSearchParams(location.search);
export const mockMac = preview.has("mac");
export const mockLinux = preview.has("linux");
export const DEMO = import.meta.env.MODE === "demo";
