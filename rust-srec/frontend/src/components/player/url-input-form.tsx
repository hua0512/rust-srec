import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { Button } from '@/components/ui/button';
import {
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Loader2, Play, Settings2, ChevronDown } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion, AnimatePresence } from 'motion/react';
import { useState } from 'react';
import type { I18n } from '@lingui/core';
import { cn } from '@/lib/utils';
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/ui/collapsible';
import { HeadersEditor } from '@/components/downloads/headers-editor';
import {
  BatchFailureList,
  type BatchFailure,
} from '@/components/shared/batch-failure-list';
import {
  MAX_CUSTOM_HEADERS,
  buildCustomHeaders,
  findIncompleteHeaderRowIndex,
  mergeHeadersCaseInsensitive,
  parseBatchUrlLines,
  type CustomHeaderRow,
  type QuickHeaderValues,
} from '@/lib/direct-download-headers';
import type { DirectStreamFormat } from '@/api/schemas/direct-downloads';
import { isValidStreamerUrl, normalizeStreamerUrl } from '@/lib/url';

const getSingleUrlSchema = (i18n: I18n) =>
  z
    .object({
      url: z
        .string()
        .min(1, i18n._(msg`URL is required`))
        .refine(isValidStreamerUrl, i18n._(msg`Please enter a valid URL`)),
      cookies: z.string().optional(),
      credential_id: z.string().optional(),
    })
    .refine((value) => !value.cookies || !value.credential_id, {
      path: ['credential_id'],
      message: i18n._(msg`Choose an account or raw cookies, not both`),
    });

const getBatchUrlSchema = (i18n: I18n) =>
  z
    .object({
      urls: z.string().min(1, i18n._(msg`Please enter at least one URL`)),
      cookies: z.string().optional(),
      credential_id: z.string().optional(),
    })
    .refine((value) => !value.cookies || !value.credential_id, {
      path: ['credential_id'],
      message: i18n._(msg`Choose an account or raw cookies, not both`),
    });

type SingleUrlFormValues = z.infer<ReturnType<typeof getSingleUrlSchema>>;
type BatchUrlFormValues = z.infer<ReturnType<typeof getBatchUrlSchema>>;

export interface UrlInputFormProps {
  onSubmitSingle: (data: {
    url: string;
    cookies?: string;
    credential_id?: string;
    headers?: Record<string, string>;
    format?: DirectStreamFormat;
  }) => void;
  /**
   * Resolves to the URLs that were not added, which stay in the box with
   * their reasons, or to `null` when none was tried, which keeps the box as
   * it is.
   */
  onSubmitBatch: (data: {
    urls: string[];
    cookies?: string;
    credential_id?: string;
    headers?: Record<string, string>;
    format?: DirectStreamFormat;
  }) => Promise<BatchFailure[] | null>;
  isLoading?: boolean;
}

export function UrlInputForm({
  onSubmitSingle,
  onSubmitBatch,
  isLoading = false,
}: UrlInputFormProps) {
  const { i18n } = useLingui();
  const [mode, setMode] = useState<'single' | 'batch'>('single');
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [format, setFormat] = useState<DirectStreamFormat>('auto');
  const [quickHeaders, setQuickHeaders] = useState<QuickHeaderValues>({});
  const [headerRows, setHeaderRows] = useState<CustomHeaderRow[]>([]);
  const [batchFailures, setBatchFailures] = useState<BatchFailure[]>([]);

  const singleForm = useForm<SingleUrlFormValues>({
    resolver: zodResolver(getSingleUrlSchema(i18n)),
    defaultValues: {
      url: '',
      cookies: '',
      credential_id: '',
    },
  });

  const batchForm = useForm<BatchUrlFormValues>({
    resolver: zodResolver(getBatchUrlSchema(i18n)),
    defaultValues: {
      urls: '',
      cookies: '',
      credential_id: '',
    },
  });

  const handleSingleSubmit = (data: SingleUrlFormValues) => {
    if (findIncompleteHeaderRowIndex(headerRows) !== -1) {
      setShowAdvanced(true);
      singleForm.setError('url', {
        message: i18n._(
          msg`Enter both a header name and value, or remove the incomplete row`,
        ),
      });
      return;
    }
    const headers = buildCustomHeaders(quickHeaders, headerRows);
    const mergedForCount = mergeHeadersCaseInsensitive(
      headers,
      data.cookies?.trim() ? { Cookie: data.cookies.trim() } : undefined,
    );
    const totalHeaders = mergedForCount
      ? Object.keys(mergedForCount).length
      : 0;
    if (totalHeaders > MAX_CUSTOM_HEADERS) {
      setShowAdvanced(true);
      singleForm.setError('url', {
        message: i18n._(
          msg`At most ${MAX_CUSTOM_HEADERS} custom headers are allowed`,
        ),
      });
      return;
    }
    if (data.credential_id && headers) {
      singleForm.setError('credential_id', {
        message: i18n._(
          msg`Choose an account or custom request headers, not both`,
        ),
      });
      return;
    }
    onSubmitSingle({
      url: normalizeStreamerUrl(data.url),
      cookies: data.cookies || undefined,
      credential_id: data.credential_id || undefined,
      headers,
      format: format !== 'auto' ? format : undefined,
    });
  };

  const handleBatchSubmit = async (data: BatchUrlFormValues) => {
    if (findIncompleteHeaderRowIndex(headerRows) !== -1) {
      setShowAdvanced(true);
      batchForm.setError('urls', {
        message: i18n._(
          msg`Enter both a header name and value, or remove the incomplete row`,
        ),
      });
      return;
    }
    const headers = buildCustomHeaders(quickHeaders, headerRows);
    const mergedForCount = mergeHeadersCaseInsensitive(
      headers,
      data.cookies?.trim() ? { Cookie: data.cookies.trim() } : undefined,
    );
    const totalHeaders = mergedForCount
      ? Object.keys(mergedForCount).length
      : 0;
    if (totalHeaders > MAX_CUSTOM_HEADERS) {
      setShowAdvanced(true);
      batchForm.setError('urls', {
        message: i18n._(
          msg`At most ${MAX_CUSTOM_HEADERS} custom headers are allowed`,
        ),
      });
      return;
    }
    if (data.credential_id && headers) {
      batchForm.setError('credential_id', {
        message: i18n._(
          msg`Choose an account or custom request headers, not both`,
        ),
      });
      return;
    }
    const urlList = parseBatchUrlLines(data.urls);
    if (urlList.length === 0) {
      batchForm.setError('urls', {
        message: i18n._(msg`Please enter at least one URL`),
      });
      return;
    }

    const failures = await onSubmitBatch({
      urls: urlList.map(normalizeStreamerUrl),
      cookies: data.cookies || undefined,
      credential_id: data.credential_id || undefined,
      headers,
      format: format !== 'auto' ? format : undefined,
    });
    if (!failures) return;
    batchForm.setValue('urls', failures.map(({ url }) => url).join('\n'));
    setBatchFailures(failures);
  };

  const directOptions = (
    <div className="space-y-3 border-t border-border/50 pt-3">
      <div className="space-y-1.5">
        <Label className="text-xs">
          <Trans>Stream Format</Trans>
        </Label>
        <Select
          value={format}
          onValueChange={(v) => setFormat(v as DirectStreamFormat)}
          disabled={isLoading}
        >
          <SelectTrigger className="h-9 text-xs">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="auto">
              <Trans>Auto-detect</Trans>
            </SelectItem>
            <SelectItem value="flv">FLV</SelectItem>
            <SelectItem value="hls">HLS (M3U8)</SelectItem>
          </SelectContent>
        </Select>
      </div>
      <HeadersEditor
        quick={quickHeaders}
        onQuickChange={setQuickHeaders}
        rows={headerRows}
        onRowsChange={setHeaderRows}
        showCookie={false}
        disabled={isLoading}
      />
    </div>
  );

  return (
    <div className="w-full max-w-md mx-auto space-y-6">
      {/* Custom Tabs */}
      <div className="grid grid-cols-2 p-1 bg-muted/40 rounded-xl border border-border/40 backdrop-blur-sm">
        <button
          type="button"
          onClick={() => setMode('single')}
          className={cn(
            'relative flex items-center justify-center gap-2 py-2.5 text-sm font-medium rounded-lg transition-all duration-300',
            mode === 'single'
              ? 'text-primary-foreground shadow-sm'
              : 'text-muted-foreground hover:text-foreground hover:bg-muted/50',
          )}
        >
          {mode === 'single' && (
            <motion.div
              layoutId="activeTab"
              className="absolute inset-0 bg-primary rounded-lg"
              transition={{ type: 'spring', bounce: 0.2, duration: 0.6 }}
            />
          )}
          <span className="relative z-10 flex items-center gap-2">
            <Trans>Single URL</Trans>
          </span>
        </button>
        <button
          type="button"
          onClick={() => setMode('batch')}
          className={cn(
            'relative flex items-center justify-center gap-2 py-2.5 text-sm font-medium rounded-lg transition-all duration-300',
            mode === 'batch'
              ? 'text-primary-foreground shadow-sm'
              : 'text-muted-foreground hover:text-foreground hover:bg-muted/50',
          )}
        >
          {mode === 'batch' && (
            <motion.div
              layoutId="activeTab"
              className="absolute inset-0 bg-primary rounded-lg"
              transition={{ type: 'spring', bounce: 0.2, duration: 0.6 }}
            />
          )}
          <span className="relative z-10 flex items-center gap-2">
            <Trans>Batch URLs</Trans>
          </span>
        </button>
      </div>

      <AnimatePresence mode="wait">
        {mode === 'single' ? (
          <motion.div
            key="single"
            initial={{ opacity: 0, x: -20 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: 20 }}
            transition={{ duration: 0.2 }}
          >
            <Form {...singleForm}>
              <form
                onSubmit={singleForm.handleSubmit(handleSingleSubmit)}
                className="space-y-4"
              >
                <FormField
                  control={singleForm.control}
                  name="url"
                  render={({ field }) => (
                    <FormItem>
                      <div className="relative group">
                        <FormControl>
                          <Input
                            placeholder="https://example.com/stream.m3u8"
                            className="h-12 pl-4 pr-4 bg-background/50 border-input/60 focus:border-primary/50 focus:ring-primary/20 backdrop-blur-sm transition-all shadow-sm group-hover:border-primary/30"
                            {...field}
                            disabled={isLoading}
                          />
                        </FormControl>
                      </div>
                      <FormMessage />
                    </FormItem>
                  )}
                />

                <Collapsible open={showAdvanced} onOpenChange={setShowAdvanced}>
                  <CollapsibleTrigger asChild>
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      className="w-full flex items-center justify-between text-muted-foreground hover:text-foreground h-9 mt-1"
                    >
                      <span className="flex items-center gap-2 text-xs uppercase tracking-wider font-semibold">
                        <Settings2 className="h-3.5 w-3.5" />
                        <Trans>Advanced Options</Trans>
                      </span>
                      <ChevronDown
                        className={cn(
                          'h-4 w-4 transition-transform duration-200',
                          showAdvanced && 'rotate-180',
                        )}
                      />
                    </Button>
                  </CollapsibleTrigger>
                  <CollapsibleContent className="space-y-4 pt-4">
                    <FormField
                      control={singleForm.control}
                      name="credential_id"
                      render={({ field }) => (
                        <FormItem>
                          <FormLabel>
                            <Trans>Account ID</Trans>
                          </FormLabel>
                          <FormControl>
                            <Input {...field} disabled={isLoading} />
                          </FormControl>
                          <FormDescription>
                            <Trans>
                              Leave empty to use the saved account selection.
                            </Trans>
                          </FormDescription>
                          <FormMessage />
                        </FormItem>
                      )}
                    />
                    <FormField
                      control={singleForm.control}
                      name="cookies"
                      render={({ field }) => (
                        <FormItem>
                          <FormLabel className="text-xs">
                            <Trans>Cookies</Trans>
                          </FormLabel>
                          <FormControl>
                            <Input
                              placeholder="key=value; key2=value2"
                              className="bg-background/50"
                              {...field}
                              disabled={isLoading}
                            />
                          </FormControl>
                        </FormItem>
                      )}
                    />
                    {directOptions}
                  </CollapsibleContent>
                </Collapsible>

                <Button
                  type="submit"
                  className="w-full h-11 bg-gradient-to-r from-primary to-primary/90 hover:from-primary/90 hover:to-primary shadow-lg shadow-primary/20 transition-all duration-300 transform hover:scale-[1.02] active:scale-[0.98]"
                  disabled={isLoading}
                >
                  {isLoading ? (
                    <>
                      <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                      <Trans>Parsing...</Trans>
                    </>
                  ) : (
                    <>
                      <Play className="mr-2 h-4 w-4 fill-current" />
                      <Trans>Parse Stream</Trans>
                    </>
                  )}
                </Button>
              </form>
            </Form>
          </motion.div>
        ) : (
          <motion.div
            key="batch"
            initial={{ opacity: 0, x: 20 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: -20 }}
            transition={{ duration: 0.2 }}
          >
            <Form {...batchForm}>
              <form
                onSubmit={batchForm.handleSubmit(handleBatchSubmit)}
                className="space-y-4"
              >
                <FormField
                  control={batchForm.control}
                  name="urls"
                  render={({ field }) => (
                    <FormItem>
                      <FormControl>
                        <Textarea
                          placeholder="https://example.com/stream1.flv&#10;https://example.com/stream2.m3u8"
                          className="min-h-[140px] font-mono text-sm bg-background/50 border-input/60 focus:border-primary/50 focus:ring-primary/20 backdrop-blur-sm transition-all shadow-sm leading-relaxed p-4"
                          {...field}
                          onChange={(event) => {
                            field.onChange(event);
                            setBatchFailures([]);
                          }}
                          disabled={isLoading}
                        />
                      </FormControl>
                      <FormMessage />
                      <BatchFailureList failures={batchFailures} />
                    </FormItem>
                  )}
                />

                <Collapsible open={showAdvanced} onOpenChange={setShowAdvanced}>
                  <CollapsibleTrigger asChild>
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      className="w-full flex items-center justify-between text-muted-foreground hover:text-foreground h-9 mt-1"
                    >
                      <span className="flex items-center gap-2 text-xs uppercase tracking-wider font-semibold">
                        <Settings2 className="h-3.5 w-3.5" />
                        <Trans>Advanced Options</Trans>
                      </span>
                      <ChevronDown
                        className={cn(
                          'h-4 w-4 transition-transform duration-200',
                          showAdvanced && 'rotate-180',
                        )}
                      />
                    </Button>
                  </CollapsibleTrigger>
                  <CollapsibleContent className="space-y-4 pt-4">
                    <FormField
                      control={batchForm.control}
                      name="credential_id"
                      render={({ field }) => (
                        <FormItem>
                          <FormLabel>
                            <Trans>Account ID</Trans>
                          </FormLabel>
                          <FormControl>
                            <Input {...field} disabled={isLoading} />
                          </FormControl>
                          <FormDescription>
                            <Trans>
                              Leave empty to use the saved account selection.
                            </Trans>
                          </FormDescription>
                          <FormMessage />
                        </FormItem>
                      )}
                    />
                    <FormField
                      control={batchForm.control}
                      name="cookies"
                      render={({ field }) => (
                        <FormItem>
                          <FormLabel className="text-xs">
                            <Trans>Cookies</Trans>
                          </FormLabel>
                          <FormControl>
                            <Input
                              placeholder="key=value; key2=value2"
                              className="bg-background/50"
                              {...field}
                              disabled={isLoading}
                            />
                          </FormControl>
                          <FormDescription>
                            <Trans>Applied to all URLs</Trans>
                          </FormDescription>
                        </FormItem>
                      )}
                    />
                    {directOptions}
                  </CollapsibleContent>
                </Collapsible>

                <Button
                  type="submit"
                  className="w-full h-11 bg-gradient-to-r from-primary to-primary/90 hover:from-primary/90 hover:to-primary shadow-lg shadow-primary/20 transition-all duration-300 transform hover:scale-[1.02] active:scale-[0.98]"
                  disabled={isLoading}
                >
                  {isLoading ? (
                    <>
                      <Loader2 className="mr-2 h-4 w-4 animate-spin" />
                      <Trans>Parsing...</Trans>
                    </>
                  ) : (
                    <>
                      <Play className="mr-2 h-4 w-4 fill-current" />
                      <Trans>Parse Batch</Trans>
                    </>
                  )}
                </Button>
              </form>
            </Form>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
