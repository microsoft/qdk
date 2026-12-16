@0 = internal constant [4 x i8] c"0_t\00"
@1 = internal constant [6 x i8] c"1_t0a\00"
@2 = internal constant [8 x i8] c"2_t0a0r\00"
@3 = internal constant [8 x i8] c"3_t0a1r\00"
@4 = internal constant [6 x i8] c"4_t1a\00"
@5 = internal constant [8 x i8] c"5_t1a0r\00"
@6 = internal constant [8 x i8] c"6_t1a1r\00"
@7 = internal constant [6 x i8] c"7_t2a\00"
@8 = internal constant [8 x i8] c"8_t2a0r\00"
@9 = internal constant [8 x i8] c"9_t2a1r\00"
@array0 = internal constant [2 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr)]
@array1 = internal constant [2 x ptr] [ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr)]
@array2 = internal constant [2 x ptr] [ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 5 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_4 = alloca i64
  %var_11 = alloca i64
  %var_18 = alloca i64
  %var_26 = alloca i64
  %var_30 = alloca i1
  call void @__quantum__rt__initialize(ptr null)
  store i64 0, ptr %var_4
  br label %block_1
block_1:
  %var_5 = load i64, ptr %var_4
  %var_6 = icmp slt i64 %var_5, 2
  br i1 %var_6, label %block_2, label %block_3
block_2:
  %var_59 = load i64, ptr %var_4
  %var_60_offset_chk = icmp slt i64 %var_59, 0
  %var_60_offset = select i1 %var_60_offset_chk, i64 1, i64 0
  %var_60 = getelementptr [2 x ptr], ptr @array0, i64 %var_60_offset, i64 %var_59
  %var_7 = load ptr, ptr %var_60
  call void @X(ptr %var_7)
  %var_10 = add i64 %var_59, 1
  store i64 %var_10, ptr %var_4
  br label %block_1
block_3:
  store i64 0, ptr %var_11
  br label %block_4
block_4:
  %var_12 = load i64, ptr %var_11
  %var_13 = icmp slt i64 %var_12, 2
  br i1 %var_13, label %block_5, label %block_6
block_5:
  %var_56 = load i64, ptr %var_11
  %var_57_offset_chk = icmp slt i64 %var_56, 0
  %var_57_offset = select i1 %var_57_offset_chk, i64 1, i64 0
  %var_57 = getelementptr [2 x ptr], ptr @array1, i64 %var_57_offset, i64 %var_56
  %var_14 = load ptr, ptr %var_57
  call void @Y(ptr %var_14)
  %var_17 = add i64 %var_56, 1
  store i64 %var_17, ptr %var_11
  br label %block_4
block_6:
  store i64 0, ptr %var_18
  br label %block_7
block_7:
  %var_19 = load i64, ptr %var_18
  %var_20 = icmp slt i64 %var_19, 2
  br i1 %var_20, label %block_8, label %block_9
block_8:
  %var_53 = load i64, ptr %var_18
  %var_54_offset_chk = icmp slt i64 %var_53, 0
  %var_54_offset = select i1 %var_54_offset_chk, i64 1, i64 0
  %var_54 = getelementptr [2 x ptr], ptr @array2, i64 %var_54_offset, i64 %var_53
  %var_21 = load ptr, ptr %var_54
  call void @H(ptr %var_21)
  call void @Z(ptr %var_21)
  call void @H(ptr %var_21)
  %var_25 = add i64 %var_53, 1
  store i64 %var_25, ptr %var_18
  br label %block_7
block_9:
  store i64 1, ptr %var_26
  br label %block_10
block_10:
  %var_27 = load i64, ptr %var_26
  %var_28 = icmp sle i64 %var_27, 8
  store i1 true, ptr %var_30
  br i1 %var_28, label %block_11, label %block_12
block_11:
  %var_50 = load i1, ptr %var_30
  br i1 %var_50, label %block_13, label %block_14
block_12:
  store i1 false, ptr %var_30
  br label %block_11
block_13:
  call void @Rx(double 1.5707963267948966, ptr inttoptr (i64 0 to ptr))
  call void @Rx(double 1.5707963267948966, ptr inttoptr (i64 1 to ptr))
  call void @Ry(double 1.5707963267948966, ptr inttoptr (i64 2 to ptr))
  call void @Ry(double 1.5707963267948966, ptr inttoptr (i64 3 to ptr))
  call void @Rz(double 1.5707963267948966, ptr inttoptr (i64 4 to ptr))
  call void @Rz(double 1.5707963267948966, ptr inttoptr (i64 5 to ptr))
  %var_51 = load i64, ptr %var_26
  %var_43 = add i64 %var_51, 1
  store i64 %var_43, ptr %var_26
  br label %block_10
block_14:
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 3 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 5 to ptr), ptr inttoptr (i64 5 to ptr))
  call void @__quantum__rt__tuple_record_output(i64 3, ptr @0)
  call void @__quantum__rt__array_record_output(i64 2, ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @3)
  call void @__quantum__rt__array_record_output(i64 2, ptr @4)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @5)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 3 to ptr), ptr @6)
  call void @__quantum__rt__array_record_output(i64 2, ptr @7)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 4 to ptr), ptr @8)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 5 to ptr), ptr @9)
  ret i64 0
}

declare void @__quantum__rt__initialize(ptr)

define internal void @X(ptr %var_9) {
block_15:
  call void @__quantum__qis__x__body(ptr %var_9)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

define internal void @Y(ptr %var_16) {
block_16:
  call void @__quantum__qis__y__body(ptr %var_16)
  ret void
}

declare void @__quantum__qis__y__body(ptr)

define internal void @H(ptr %var_23) {
block_17:
  call void @__quantum__qis__h__body(ptr %var_23)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @Z(ptr %var_24) {
block_18:
  call void @__quantum__qis__z__body(ptr %var_24)
  ret void
}

declare void @__quantum__qis__z__body(ptr)

define internal void @Rx(double %var_31, ptr %var_32) {
block_19:
  call void @__quantum__qis__rx__body(double %var_31, ptr %var_32)
  ret void
}

declare void @__quantum__qis__rx__body(double, ptr)

define internal void @Ry(double %var_35, ptr %var_36) {
block_20:
  call void @__quantum__qis__ry__body(double %var_35, ptr %var_36)
  ret void
}

declare void @__quantum__qis__ry__body(double, ptr)

define internal void @Rz(double %var_39, ptr %var_40) {
block_21:
  call void @__quantum__qis__rz__body(double %var_39, ptr %var_40)
  ret void
}

declare void @__quantum__qis__rz__body(double, ptr)

declare void @__quantum__qis__mresetz__body(ptr, ptr) #1

declare void @__quantum__rt__tuple_record_output(i64, ptr)

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="6" "required_num_results"="6" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
