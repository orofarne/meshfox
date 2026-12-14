import { defineConfig } from "@playwright/test";
import config from "./playwright.config";

// Focused execution of the projects registered in the ordinary test:e2e suite.
// Keep their fixtures, browsers and server definitions in the main config.
const projects = config.projects!.filter(project => project.name?.endsWith("-mobile"));
const urls = new Set(projects.map(project => `${project.use!.baseURL}/api/canvas`));
const servers = Array.isArray(config.webServer) ? config.webServer : [config.webServer!];

export default defineConfig({
  ...config,
  projects,
  webServer: servers.filter(server => urls.has(server.url!)),
});
