// Keep browser checks off the desktop. Linux needs matching Vulkan and ANGLE
// implementations so Chrome can read back WebGPU canvases on software adapters.
export const headlessFlags = [
  "--headless=new",
  "--enable-unsafe-swiftshader",
  "--enable-unsafe-webgpu",
  ...(process.platform === "linux"
    ? ["--enable-features=Vulkan", "--use-angle=swiftshader", "--use-vulkan=swiftshader"]
    : []),
];
