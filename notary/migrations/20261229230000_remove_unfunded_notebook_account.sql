-- Remove the live tip of the unfunded first account change in notary 1 notebook 1025767.
-- Signed notebook, origin and notarization history remain available for audit.
-- Exact header and tip checks keep this incident repair away from different or later state.
DELETE FROM balance_tips
WHERE key = decode('920355d42f517f980050fa1159bd7f2f5078bb2642516d606768c8c6a786f791', 'hex')
  AND value = decode('b7c50aba371d136a7a55f67ab39a2f9cfac0a8ad8e0b4ef57e375972fb3eb1ed', 'hex')
  AND last_changed_notebook = 1025767
  AND last_changed_tick = 29975614
  AND EXISTS (
      SELECT 1 FROM notebook_headers
      WHERE notebook_number = 1025767
        AND notary_id = 1
        AND hash = decode('e94af4a083aa83a7faac4ce661439b9c7d58165236d1f41f847dd6d67955da60', 'hex')
  );

-- Restarting the notary reloads unresolved failures. Resolve only this notebook's pause,
-- and only after its live account state is gone.
UPDATE notebook_audit_failures
SET is_resolved = true, last_updated = now()
WHERE notebook_number = 1025767
  AND hash = decode('e94af4a083aa83a7faac4ce661439b9c7d58165236d1f41f847dd6d67955da60', 'hex')
  AND is_resolved = false
  AND NOT EXISTS (
      SELECT 1 FROM balance_tips
      WHERE key = decode('920355d42f517f980050fa1159bd7f2f5078bb2642516d606768c8c6a786f791', 'hex')
  )
  AND EXISTS (
      SELECT 1 FROM notebook_headers
      WHERE notebook_number = 1025767
        AND notary_id = 1
        AND hash = decode('e94af4a083aa83a7faac4ce661439b9c7d58165236d1f41f847dd6d67955da60', 'hex')
  );
