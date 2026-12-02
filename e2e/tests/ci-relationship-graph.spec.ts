import { expect, test, type Page } from '@playwright/test';
import { chooseOption } from '../helpers/chooseOption';

function ci(id: string, type: string) {
  return { id, name: id, ci_type_id: type, ci_type_key: type, ci_type_name: type, lifecycle_state: 'active', cloud_region: 'east' };
}
const firstPod = ci('checkout-7f', 'k8s_pod');
const worker = ci('worker-03', 'k8s_node');
const secondPod = ci('checkout-9c', 'k8s_pod');
const workload = ci('checkout-deployment', 'k8s_workload');

function relationship(id: string, src_ci: typeof firstPod, dst_ci: typeof worker, kind: string, label: string) {
  return { id, src_ci, dst_ci, src_ci_id: src_ci.id, dst_ci_id: dst_ci.id, src_ci_name: src_ci.name, dst_ci_name: dst_ci.name,
    association_kind_id: kind, association_kind_key: kind, association_kind_name: label,
    association_kind_builtin: true, is_directional: true, source: 'discovery' };
}
const links = [
  relationship('first-on-worker', firstPod, worker, 'run_on', 'Runs on'),
  relationship('workload-contains-first', workload, firstPod, 'contains', 'Contains'),
  relationship('second-on-worker', secondPod, worker, 'run_on', 'Runs on'),
];

async function showNeighborhood(page: Page) {
  await page.route('**/api/v1/orgs/*/cis/**', route => {
    const { pathname } = new URL(route.request().url());
    const [id, associations] = pathname.split('/cis/')[1].split('/');
    if (associations === 'associations') {
      const rows = links.filter(edge => edge.src_ci_id === id || edge.dst_ci_id === id);
      return route.fulfill({ json: { data: rows, meta: { page: 1, per_page: 30, total: rows.length, total_pages: 1 } } });
    }
    const entry = [firstPod, worker, secondPod, workload].find(node => node.id === id);
    return entry ? route.fulfill({ json: { data: entry } }) : route.fulfill({ status: 404, json: {} });
  });
  await page.goto('/ci-topology?view=graph&ci=' + firstPod.id);
  await expect(page.getByRole('heading', { name: 'Relationships around ' + firstPod.name })).toBeVisible();
}

test('shows the CI diagram and expands another pod on the same worker', async ({ page }) => {
  await showNeighborhood(page);
  const graph = page.getByRole('region', { name: 'Relationships around ' + firstPod.name });
  await expect(graph.getByRole('figure', { name: 'Diagram' })).toBeVisible();
  await expect(graph.locator('canvas')).toHaveCount(0);
  const workerButton = graph.getByRole('button', { name: worker.name, exact: true });
  const workerPosition = () => workerButton.evaluate(marker => marker.style.transform);
  await expect.poll(workerPosition).toContain('translate');
  const originalPosition = await workerPosition();
  await graph.getByRole('button', { name: 'Zoom out', exact: true }).click();
  await expect.poll(workerPosition).not.toBe(originalPosition);
  await workerButton.click();
  await graph.getByRole('button', { name: 'Expand connections' }).click();
  await expect(graph.getByRole('button', { name: secondPod.name, exact: true })).toBeVisible();
  await expect(graph.getByText('4 CIs · 3 relationships in view')).toBeVisible();
  await chooseOption(graph.getByRole('combobox', { name: 'Relationship type' }), 'Runs on');
  await expect(graph.getByText('3 CIs · 2 relationships in view')).toBeVisible();
  await expect(graph.getByRole('button', { name: workload.name, exact: true })).toHaveCount(0);
  await graph.getByRole('button', { name: firstPod.name + ' · Runs on · ' + worker.name }).click();
  await expect(graph.getByRole('complementary', { name: 'Relationship details' }).getByText('Discovery')).toBeVisible();
});

test('supports keyboard exploration through the relationship list on a narrow viewport', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await showNeighborhood(page);
  await page.getByRole('button', { name: 'Relationship list', exact: true }).press('Enter');
  const table = page.getByRole('table', { name: 'Relationship list' });
  await expect(table).toBeVisible();
  await table.getByRole('button', { name: worker.name, exact: true }).press('Enter');
  await page.getByRole('button', { name: 'Expand connections' }).press('Enter');
  await expect(table.getByRole('button', { name: secondPod.name, exact: true })).toBeVisible();
  await table.getByRole('button', { name: secondPod.name, exact: true }).press('Enter');
  await page.getByRole('button', { name: 'Center on this CI' }).press('Enter');
  await expect(page).toHaveURL(new RegExp('ci=' + secondPod.id));
  await expect(page.getByRole('heading', { name: 'Relationships around ' + secondPod.name })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
});
