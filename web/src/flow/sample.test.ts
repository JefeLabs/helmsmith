// The app's sample flow is the designer's own: the flows model's template `review-and-ship` is
// flow-designer's first sample flow, exactly. The package does not export its sample, so its
// source is read.
import { describe, expect, test } from "vitest";
import template from "../../../crates/features/flows/model/templates/review-and-ship.flow.json";
import { SAMPLE_CATALOG } from "../../../platform/harness/flow-designer/src/sample-catalog";

describe("the sample flow", () => {
  test("the_app_s_sample_is_the_designer_s", () => {
    expect(template).toEqual(SAMPLE_CATALOG.flows[0]);
  });
});
