-- What a completed step had to do, so DAG lists can count the steps that had
-- nothing to work with without reading each job's execution info.
--
-- NULL means the step processed its inputs, has not completed, or completed
-- before outcomes were recorded. 'nothing_to_do' marks a step whose job
-- skipped every input or that received no files and ran without a job;
-- 'partially_skipped' marks a job that skipped some inputs. The status columns
-- and their constraints are unchanged: such steps stay COMPLETED.
ALTER TABLE dag_step_execution ADD COLUMN outcome TEXT;
